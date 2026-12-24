import AppKit
import QuartzCore

@testable import LilCodeClient
@testable import Pixelbook

/// The independent display link records *all* callbacks, including those
/// between actions. A click returning early does not establish a good frame.
@MainActor
final class InteractionMeter: NSObject {
    private let clock: ReadingClock
    private let window: NSWindow
    private let burst = ProcessInfo.processInfo.environment["LIL_BURST"] == "1"
    private var link: CADisplayLink?
    private var dates: [Double] = []
    private var waiter: CheckedContinuation<Void, Error>?
    private var watchdog: Task<Void, Never>?
    private var deadline = 0.0
    private(set) var surfaces = [String: [Double?]]()
    /// Some AppKit wheel events are deferred. Capture movement without
    /// holding the next input back a frame while polling for its predecessor.
    private final class Wheel {
        let view: NSScrollView
        let before: CGFloat
        let delta: Int
        var moved: Double?

        @MainActor init(_ view: NSScrollView, delta: Int) {
            self.view = view
            before = view.documentVisibleRect.minY
            self.delta = delta
        }

        func matches(_ offset: CGFloat?) -> Bool {
            guard let offset else { return false }
            return delta < 0 ? offset < before : offset > before
        }
    }
    private let scroll: NSScrollView
    private var wheel: Wheel?

    @objc private func moved(_ notification: Notification) {
        if let wheel, notification.object as? NSClipView === wheel.view.contentView,
            wheel.moved == nil, wheel.matches(wheel.view.documentVisibleRect.minY)
        {
            wheel.moved = CACurrentMediaTime()
        }
    }

    private struct Pending {
        let name: String
        let receipt: Int
        let start: Double
        let sent: Double
        let layout: Double
        let feedback: Double
        var wheel: Wheel? = nil
    }
    private var pending: [Pending] = []

    init(_ window: NSWindow, scroll: NSScrollView) throws {
        self.window = window
        self.scroll = scroll
        clock = try ReadingClock(window: window, scroll: scroll, hz: 120)
        super.init()
        observeMotion(in: scroll)
    }

    func observeMotion(in view: NSScrollView) {
        NotificationCenter.default.addObserver(
            self, selector: #selector(moved(_:)), name: NSView.boundsDidChangeNotification,
            object: view.contentView)
    }

    func start() async throws {
        let link = window.displayLink(target: self, selector: #selector(frame))
        link.preferredFrameRateRange = .init(minimum: 120, maximum: 120, preferred: 120)
        link.add(to: .main, forMode: .common)
        self.link = link
        watchdog = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled, let self else { return }
                // A system modal may have occupied the previous tick for
                // seconds. Count a stall from the request for the next tick.
                if waiter != nil, CACurrentMediaTime() > deadline {
                    waiter?.resume(throwing: ReadingError.message("No display callback before the deadline."))
                    waiter = nil
                }
            }
        }
        _ = try await clock.present()
        for _ in 0..<12 { try await next() }
        dates.removeAll(keepingCapacity: true)
    }

    func stop() {
        guard link != nil else { return }
        NotificationCenter.default.removeObserver(self)
        watchdog?.cancel()
        link?.invalidate()
        link = nil
        clock.stop()
    }

    @objc private func frame() {
        dates.append(CACurrentMediaTime())
        waiter?.resume()
        waiter = nil
    }

    func next(timeout: Double = 3) async throws {
        try Task.checkCancellation()
        deadline = CACurrentMediaTime() + timeout
        try await withCheckedThrowingContinuation { waiter = $0 }
    }

    func settle(timeout: Double = 2, _ condition: () -> Bool) async throws {
        let end = CACurrentMediaTime() + timeout
        while !condition() {
            guard CACurrentMediaTime() < end else {
                throw ReadingError.message(
                    "Transition did not complete after \(pending.last?.name ?? "startup")")
            }
            try await next(timeout: max(3, end - CACurrentMediaTime()))
        }
    }

    // Discrete gestures start after the previous marker. Rapid mode and
    // continuous typing/scrolling deliberately allow coalesced frames. No
    // part of the previous wait contributes to the next input's duration.
    private func prepareInput(continuous: Bool = false) async throws {
        try await next()
        guard !burst, !continuous, let last = pending.last else { return }
        while clock.time(last.receipt) == nil && CACurrentMediaTime() - last.start < 0.12 {
            try await next()
        }
    }

    /// Dispatch synthetic inputs only to this fixture. For animated changes
    /// wait for the first updated geometry before requesting its transaction mark.
    func measure(
        _ name: String, wheel delta: Int? = nil, in viewport: NSScrollView? = nil,
        continuous: Bool = false, content: (() -> Bool)? = nil,
        _ action: () throws -> Void, changed: () -> Bool
    ) async throws {
        try await prepareInput(continuous: continuous)
        let view = viewport ?? scroll
        wheel = delta.map { Wheel(view, delta: $0) }
        let start = CACurrentMediaTime()
        try action()
        let sent = CACurrentMediaTime()
        window.layoutIfNeeded()
        window.contentView?.layoutSubtreeIfNeeded()
        let layout = CACurrentMediaTime()
        if !changed() {
            if continuous {
                throw ReadingError.message("Missing draft or transcript during continuous input")
            }
            do { try await settle(changed) } catch {
                throw ReadingError.message("No feedback for \(name)")
            }
        }
        let feedback = wheel == nil ? CACurrentMediaTime() : layout
        let receipt = try clock.mark(observing: view)
        pending.append(
            Pending(
                name: name, receipt: receipt, start: start, sent: sent, layout: layout, feedback: feedback,
                wheel: wheel))
        if let content {
            let ready = content()
            if !ready { try await settle(content) }
            let arrived = ready ? feedback : CACurrentMediaTime()
            let index = ready ? receipt : try clock.mark()
            pending.append(
                Pending(
                    name: name + ".content", receipt: index, start: start, sent: sent, layout: layout,
                    feedback: arrived))
        }
    }

    func observe(_ name: String, since start: Double) {
        surfaces[name, default: []].append((CACurrentMediaTime() - start) * 1_000)
    }

    func nativeControls(_ sidebar: Sidebar, thread: UUID) async throws {
        for (name, item) in [
            ("background", Optional<SidebarRow.Item>.none),
            ("heading", SidebarRow.Item.group(.pinned)),
            ("row", SidebarRow.Item.thread(thread)),
        ] {
            try await prepareInput()
            let start = CACurrentMediaTime()
            let menu = sidebar.contextMenu(for: item)
            surfaces[name + ".menuBuild", default: []].append((CACurrentMediaTime() - start) * 1000)
            let timing = MenuTiming()
            timing.show(menu, in: sidebar.list)
            surfaces[name + ".menuTracking", default: []].append(
                timing.tracking.map { ($0 - start) * 1000 })
            surfaces[name + ".menuWindow", default: []].append(timing.visible.map { ($0 - start) * 1000 })
        }
    }

    private func samples(since origin: Double) -> [InteractionSample] {
        pending.map { frame -> InteractionSample in
            func elapsed(_ time: Double) -> Double { (time - frame.start) * 1000 }
            var feedback: Double? = frame.feedback
            var draw = clock.paintTime(frame.receipt)
            if let wheel = frame.wheel {
                feedback = wheel.moved.map { max(frame.feedback, $0) }
                // Coalesced events or a marker rendered before the scroll
                // moved are unconfirmed, even when the GPU has a timestamp.
                if !wheel.matches(clock.paintOffset(frame.receipt))
                    || (draw ?? 0) < (wheel.moved ?? .infinity)
                {
                    draw = nil
                }
            }
            return InteractionSample(
                action: frame.name, startMS: (frame.start - origin) * 1000, dispatch: elapsed(frame.sent),
                layout: elapsed(frame.layout),
                feedbackReady: feedback.map(elapsed),
                paint: draw.map(elapsed),
                presented: draw == nil ? nil : clock.time(frame.receipt).map(elapsed))
        }
    }

    private var intervals: [Double] {
        zip(dates, dates.dropFirst()).map { ($1 - $0) * 1000 }
    }

    func report(
        agents: Int, rounds: Int, audit: StreamCheck, revision: String,
        including first: InteractionMeter
    ) async throws -> InteractionReport {
        // Read both sets of receipts only after the final transaction is presented.
        try await Task.sleep(for: .milliseconds(100))
        guard let origin = first.pending.first?.start else { throw ReadingError.message("Empty timing run") }
        let samples = first.samples(since: origin) + samples(since: origin)
        let separate = first.surfaces.merging(surfaces, uniquingKeysWith: +)
        return InteractionReport(
            budgetMS: FrameDistribution.budget, burst: burst,
            chip: ProcessInfo.processInfo.environment["LIL_CHIP"] ?? "Unknown",
            os: ProcessInfo.processInfo.operatingSystemVersionString,
            revision: revision, screenHz: window.screen?.maximumFramesPerSecond ?? 0,
            scale: window.backingScaleFactor,
            frameIntervals: FrameDistribution(first.intervals + intervals),
            occluded: first.clock.occluded || clock.occluded,
            hot: first.clock.hot || clock.hot,
            reduceMotion: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion, agents: agents,
            rounds: rounds,
            eventsPerSecondPerAgent: agents == 0 ? 0 : LocalStream.rate,
            bytesPerEvent: LocalStream.chunkSize,
            ticksPerAgent: audit.ticks, bytesChecked: audit.data.reduce(0) { $0 + $1.count },
            streamDelay: FrameDistribution(audit.lag),
            surfaces: separate.mapValues(FrameDistribution.init), observations: separate,
            groups: Dictionary(grouping: samples, by: \.action).mapValues(InteractionSummary.init),
            samples: samples)
    }
}

/// Menus run a nested event loop in their own windows. Only use our
/// process's AppKit notifications. Never sample windows of other apps.
@MainActor
private final class MenuTiming: NSObject {
    var tracking: Double?
    var visible: Double?
    private weak var menu: NSMenu?
    private var deadline: Double = 0

    func show(_ menu: NSMenu, in view: NSView) {
        self.menu = menu
        let center = NotificationCenter.default
        center.addObserver(
            self, selector: #selector(begin), name: NSMenu.didBeginTrackingNotification, object: menu)
        center.addObserver(
            self, selector: #selector(changed(_:)), name: NSWindow.didChangeOcclusionStateNotification,
            object: nil
        )
        deadline = CACurrentMediaTime() + 0.75
        let timer = Timer(
            timeInterval: 0.002, target: self, selector: #selector(close), userInfo: nil, repeats: true)
        RunLoop.main.add(timer, forMode: .common)
        RunLoop.main.add(timer, forMode: .eventTracking)
        defer {
            timer.invalidate()
            center.removeObserver(self)
        }
        menu.popUp(positioning: nil, at: CGPoint(x: 85, y: view.bounds.midY), in: view)
    }

    @objc private func begin() { tracking = CACurrentMediaTime() }

    @objc private func changed(_ note: Notification) {
        guard visible == nil, tracking != nil, let panel = note.object as? NSWindow,
            panel.level == .popUpMenu, panel.isVisible, panel.occlusionState.contains(.visible)
        else { return }
        visible = CACurrentMediaTime()
    }

    @objc private func close() {
        if visible != nil || CACurrentMediaTime() > deadline { menu?.cancelTrackingWithoutAnimation() }
    }
}
