import CoreGraphics
import Foundation
import LilCodeTranscript
import QuartzCore

struct RenderSettings: Sendable {
    var size: CGSize
    var scale: CGFloat
    var overscan: CGFloat
    var caching: Bool
}

struct RenderRecord: Sendable, Codable {
    let revision: Int
    let started: Double
    let parsed: Double
    let finished: Double
    let metrics: ViewportMetrics
    let rebuiltReplyBlocks: Int
    let sharedBitmap: Bool
}

struct PreparedTranscript: Sendable {
    let frame: TranscriptFrame
    let texture: TranscriptTexture?
    let record: RenderRecord
    let receipt: StreamReceipt?
    let consumedScroll: CGFloat
    let nativeSyntax: Bool
    let imageLoaded: Bool
    var revision: Int { record.revision }
}

struct PipelineAudit: Sendable, Codable {
    var highWaterRevisions = 0
    var highWaterEvents = 0
    var offered = 0
    var coalesced = 0
    var stale = 0
    var supersededFrames = 0
    var renderErrors = 0
    var verifiedFinalReply = false
    var records = [RenderRecord]()
}

/// A single active reply gets one renderer and one pending snapshot. Background
/// agents never enter this queue. Only immutable frames cross to the display.
final class TranscriptPipeline: @unchecked Sendable {
    enum Action: Sendable {
        case scroll(CGFloat)
        case jump(TextPosition)
        case follow
        case refresh
        case toggle(String)
        case select(TranscriptSelection?)
        case image(CGImage)
        case appearance(TranscriptTheme)
    }

    private struct Batch {
        var settings: RenderSettings?
        var revision: ReplyRevision?
        var events = [Action]()
        var empty: Bool { settings == nil && revision == nil && events.isEmpty }

        mutating func add(_ action: Action) {
            switch (events.last, action) {
            case (.scroll(let old), .scroll(let delta)):
                events[events.count - 1] = .scroll(old + delta)
            case (.select, .select), (.appearance, .appearance), (.jump, .jump):
                events[events.count - 1] = action
            case (.toggle(let first), .toggle(let next)) where first == next:
                events.removeLast()
            default: events.append(action)
            }
        }
    }

    // Everything in Inbox is protected by the lock. Renderer, settings, last
    // and imageLoaded are exclusively owned by queue.
    private struct Inbox {
        var stager: TranscriptStager?
        var pending = Batch()
        var latest = 0
        var rendering = false
        var stopped = false
        var frame: PreparedTranscript?
        var audit = PipelineAudit()
    }
    private let queue = DispatchQueue(label: "playground.visible-reply", qos: .userInitiated)
    private let lock = NSLock()
    private var inbox = Inbox()
    private let available: @MainActor @Sendable () -> Void
    private let initialTheme: TranscriptTheme
    private let libraryURL: URL?
    private var renderer: TranscriptRenderer?
    private var settings: RenderSettings?
    private var last: ReplyRevision?
    private var imageLoaded = false
    private var consumedScroll: CGFloat = 0

    init(theme: TranscriptTheme, libraryURL: URL? = nil, available: @escaping @MainActor @Sendable () -> Void) {
        initialTheme = theme
        self.libraryURL = libraryURL
        self.available = available
    }

    func loadImage(fallback: CGImage?, after delay: Double) {
        queue.asyncAfter(deadline: .now() + delay) { [weak self] in
            guard let self, !lock.withLock({ inbox.stopped }), let image = MixedTranscript.loadIcon() ?? fallback
            else { return }
            perform(.image(image))
        }
    }

    func stageForDisplay(_ stager: TranscriptStager?) {
        enqueue { inbox in
            inbox.stager = stager
            if stager != nil { inbox.pending.events.append(.refresh) }
        }
    }

    func resize(_ settings: RenderSettings) {
        enqueue { $0.pending.settings = settings }
    }
    func perform(_ action: Action) {
        enqueue { $0.pending.add(action) }
    }

    func submit(_ revision: ReplyRevision) {
        enqueue { state in
            state.audit.offered += 1
            guard revision.receipt.revision > state.latest else {
                state.audit.stale += 1
                return
            }
            if state.pending.revision != nil { state.audit.coalesced += 1 }
            state.latest = revision.receipt.revision
            state.pending.revision = revision
            state.audit.highWaterRevisions = 1
        }
    }

    private func enqueue(_ update: (inout Inbox) -> Void) {
        let schedule = lock.withLock {
            guard !inbox.stopped else { return false }
            update(&inbox)
            inbox.audit.highWaterEvents = max(inbox.audit.highWaterEvents, inbox.pending.events.count)
            guard !inbox.rendering, !inbox.pending.empty else { return false }
            inbox.rendering = true
            return true
        }
        if schedule { queue.async { [weak self] in self?.drain() } }
    }

    private func drain() {
        let batch: Batch? = lock.withLock {
            guard !inbox.stopped, !inbox.pending.empty else {
                inbox.rendering = false
                return nil
            }
            let next = inbox.pending
            inbox.pending = Batch()
            return next
        }
        guard let batch else { return }
        autoreleasepool {
            do {
                if let frame = try render(batch) { publish(frame) }
            } catch {
                lock.withLock { inbox.audit.renderErrors += 1 }
            }
        }
        // Yield after each batch so that a copy request is never starved.
        queue.async { [weak self] in self?.drain() }
    }

    private func render(_ batch: Batch) throws -> PreparedTranscript? {
        let started = CACurrentMediaTime()
        if let value = batch.settings { settings = value }
        if renderer == nil {
            renderer = TranscriptRenderer(
                history: MixedTranscript.history, reply: MixedTranscript.reply(""),
                continuation: MixedTranscript.continuation, expanded: MixedTranscript.expanded,
                theme: initialTheme,
                renderers: ["checks": CheckSummary()], libraryURL: libraryURL)
        }
        guard let renderer else { return nil }
        if let settings { renderer.cachesEnabled = settings.caching }
        var rebuilt = 0
        if let revision = batch.revision {
            rebuilt = renderer.replaceMarkdownReply("live", source: revision.source)
            last = revision
        }
        for action in batch.events {
            switch action {
            case .refresh: break
            case .appearance(let theme): renderer.updateTheme(theme)
            case .scroll(let delta):
                consumedScroll += delta
                renderer.scroll(by: delta)
            case .jump(let position): renderer.jump(position)
            case .follow: renderer.follow()
            case .toggle(let id): renderer.toggle(id)
            case .select(let range): renderer.selection = range
            case .image(let image):
                renderer.setImage(image, for: "icon")
                imageLoaded = true
            }
        }
        let parsed = CACurrentMediaTime()
        guard let settings else { return nil }
        let stager = lock.withLock { inbox.stager }
        var lease: TranscriptStager.Lease?
        let frame = try renderer.render(size: settings.size, scale: settings.scale, overscan: settings.overscan) {
            width, height, stride in
            lease = stager?.acquire(width: width, height: height, stride: stride)
            return lease
        }
        let texture = stager?.prepare(frame, lease: lease)
        if stager != nil && texture == nil { throw PresentationError.resourceUnavailable }
        let record = RenderRecord(
            revision: last?.receipt.revision ?? 0, started: started, parsed: parsed,
            finished: CACurrentMediaTime(), metrics: frame.metrics, rebuiltReplyBlocks: rebuilt,
            sharedBitmap: lease != nil)
        return PreparedTranscript(
            frame: frame, texture: texture, record: record, receipt: last?.receipt,
            consumedScroll: consumedScroll, nativeSyntax: renderer.hasHighlighter, imageLoaded: imageLoaded)
    }

    private func publish(_ frame: PreparedTranscript) {
        let notify = lock.withLock {
            guard !inbox.stopped else { return false }
            inbox.audit.records.append(frame.record)
            let needsCallback = inbox.frame == nil
            if !needsCallback { inbox.audit.supersededFrames += 1 }
            inbox.frame = frame
            return needsCallback
        }
        if notify { DispatchQueue.main.async(execute: available) }
    }

    func take() -> PreparedTranscript? {
        lock.withLock {
            let value = inbox.frame
            inbox.frame = nil
            return value
        }
    }

    func copy(_ selection: TranscriptSelection, completion: @escaping @MainActor @Sendable (String) -> Void) {
        queue.async { [weak self] in
            guard let self, let renderer, !lock.withLock({ inbox.stopped }) else { return }
            let string = renderer.copy(selection)
            DispatchQueue.main.async { completion(string) }
        }
    }

    func stop() {
        lock.withLock {
            inbox.stopped = true
            inbox.pending = Batch()
            inbox.frame = nil
        }
    }

    /// Synchronous only for validation after the display link has stopped.
    func audit() -> (PipelineAudit, String) {
        queue.sync {
            let text = last?.source ?? ""
            var audit = lock.withLock { inbox.audit }
            audit.verifiedFinalReply = renderer?.replyMatches(MixedTranscript.reply(text)) == true
            return (audit, text)
        }
    }
}
