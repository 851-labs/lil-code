import AppKit
import Metal
import QuartzCore
import os

enum ReadingError: LocalizedError {
    case message(String)
    var errorDescription: String? {
        switch self {
        case .message(let message): message
        }
    }
}

/// A tiny mark inside the same window links AppKit drawing to a Core Animation
/// transaction. It supplies an estimate of the pacing of that transaction only.
/// The scroll surface, all text, and all controls remain native AppKit.
@MainActor final class ReadingClock: NSObject {
    private final class Witness: NSView {
        var step = 0
        var draws = [Int: Double]()
        weak var scroll: NSScrollView?
        var offsets = [Int: Double]()
        override func draw(_ dirtyRect: NSRect) {
            NSColor(white: step.isMultiple(of: 2) ? 0.76 : 0.78, alpha: 1).setFill()
            bounds.fill()
            if let scroll { offsets[step] = Double(scroll.documentVisibleRect.minY) }
            draws[step] = CACurrentMediaTime()
        }
    }

    // Stay inside the reading gutter even at the narrowest width. A marker
    // tucked inside a rounded window corner can be culled by the compositor.
    private let paint = Witness(frame: CGRect(x: 268, y: 120, width: 4, height: 4))
    private let tile = NSView(frame: CGRect(x: 262, y: 120, width: 4, height: 4))
    private let layer = CAMetalLayer()
    private let queue: any MTLCommandQueue
    private let receipts = OSAllocatedUnfairLock(initialState: [Int: Double]())
    private var link: CADisplayLink?
    private var waiting: CheckedContinuation<Double, Never>?
    private var next = 0
    private let window: NSWindow
    let hz: Int
    private(set) var occluded = false
    private(set) var hot = false
    private(set) var lastProgress = CACurrentMediaTime()

    init(window: NSWindow, scroll: NSScrollView, hz: Int) throws {
        self.window = window
        self.hz = hz
        guard let device = MTLCreateSystemDefaultDevice(), let commands = device.makeCommandQueue() else {
            throw ReadingError.message("Window timing needs Metal")
        }
        queue = commands
        super.init()
        paint.scroll = scroll
        layer.device = device
        layer.pixelFormat = .bgra8Unorm
        layer.framebufferOnly = true
        layer.presentsWithTransaction = true
        layer.maximumDrawableCount = 3
        layer.contentsScale = window.backingScaleFactor
        layer.drawableSize = CGSize(width: 8, height: 8)
        tile.layer = layer
        tile.wantsLayer = true
        paint.wantsLayer = true
        window.contentView?.addSubview(tile)
        window.contentView?.addSubview(paint)
    }

    func start() {
        let dl = window.displayLink(target: self, selector: #selector(tick(_:)))
        let rate = Float(hz)
        dl.preferredFrameRateRange = CAFrameRateRange(minimum: rate, maximum: rate, preferred: rate)
        dl.add(to: .main, forMode: .common)
        link = dl
    }

    func stop() {
        link?.invalidate()
        link = nil
        tile.removeFromSuperview()
        paint.removeFromSuperview()
    }

    @objc private func tick(_ sender: CADisplayLink) {
        guard let resume = waiting else { return }
        waiting = nil
        lastProgress = CACurrentMediaTime()
        resume.resume(returning: lastProgress)
    }

    func refresh() async -> Double {
        await withCheckedContinuation { waiting = $0 }
    }

    @discardableResult func mark(observing viewport: NSScrollView? = nil) throws -> Int {
        if let viewport { paint.scroll = viewport }
        lastProgress = CACurrentMediaTime()
        let i = next
        next += 1
        if i.isMultiple(of: 30) {
            if !window.isVisible || !window.occlusionState.contains(.visible) { occluded = true }
            if ProcessInfo.processInfo.thermalState.rawValue >= ProcessInfo.ThermalState.serious.rawValue {
                hot = true
            }
        }
        paint.step = i
        paint.needsDisplay = true
        guard let drawable = layer.nextDrawable(), let command = queue.makeCommandBuffer() else {
            throw ReadingError.message("Could not acquire a window timing surface")
        }
        let pass = MTLRenderPassDescriptor()
        let color = pass.colorAttachments[0]!
        color.texture = drawable.texture
        color.loadAction = .clear
        color.storeAction = .store
        color.clearColor = MTLClearColorMake(i.isMultiple(of: 2) ? 0.76 : 0.78, 0.76, 0.82, 1)
        guard let encoder = command.makeRenderCommandEncoder(descriptor: pass) else {
            throw ReadingError.message("Could not encode the window marker")
        }
        encoder.endEncoding()
        let book = receipts
        drawable.addPresentedHandler { value in
            let time = value.presentedTime
            book.withLock { $0[i] = time }
        }
        command.commit()
        command.waitUntilScheduled()
        drawable.present()
        return i
    }

    func paintTime(_ i: Int) -> Double? { paint.draws[i] }
    func paintOffset(_ i: Int) -> CGFloat? { paint.offsets[i].map { CGFloat($0) } }

    func time(_ i: Int) -> Double? {
        guard let draw = paint.draws[i], let time = receipts.withLock({ $0[i] }), time >= draw else { return nil }
        return time
    }

    func present() async throws -> Double {
        // Core Animation may coalesce the initial transaction while ordering
        // a new window. Use the earliest observed draw, including that wait.
        let first = try mark()
        let start = CACurrentMediaTime()
        var last = first
        var retry = start + 2 / Double(hz)
        repeat {
            try await Task.sleep(for: .milliseconds(1))
            for i in first...last {
                if let value = time(i) { return value }
            }
            if CACurrentMediaTime() >= retry {
                last = try mark()
                retry = CACurrentMediaTime() + 2 / Double(hz)
            }
        } while CACurrentMediaTime() - start < 2
        let observed = receipts.withLock { $0.count }
        throw ReadingError.message(
            "Missing window evidence after \(paint.draws.count) draws and \(observed) receipts")
    }

    func populate(_ frames: inout [ReadingFrame], resize: Bool = false) {
        let times = receipts.withLock { $0 }
        for i in frames.indices {
            let index = frames[i].index
            // A wheel event can move the clip view after dispatch has returned.
            if !resize, let position = paint.offsets[index] { frames[i].position = position }
            frames[i].paint = paint.draws[index]
            frames[i].presented = times[index]
        }
    }
}

/// Sampling outside the main actor also captures memory spikes during long stalls.
final class FootprintSampler {
    private let readings = OSAllocatedUnfairLock(initialState: [MemoryReading]())
    private let timer = DispatchSource.makeTimerSource(queue: .global(qos: .utility))

    init() {
        timer.schedule(deadline: .now(), repeating: .milliseconds(100))
        timer.setEventHandler { [readings] in
            let value = MemoryReading.current()
            readings.withLock { $0.append(value) }
        }
        timer.resume()
    }

    func stop() -> [MemoryReading] {
        timer.cancel()
        return readings.withLock { $0 }
    }
}
