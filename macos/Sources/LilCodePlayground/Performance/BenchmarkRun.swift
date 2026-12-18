import AppKit
import QuartzCore

/// Observe complete main run-loop busy spans, including AppKit work outside
/// our own callbacks. A span can cover multiple input events or callbacks.
@MainActor private final class MainLoopObserver {
    var intervals = [MainWork]()
    private var started: Double?
    private var observer: CFRunLoopObserver?

    func start() {
        let activity = CFRunLoopActivity.afterWaiting.rawValue | CFRunLoopActivity.beforeWaiting.rawValue
        let observer = CFRunLoopObserverCreateWithHandler(nil, activity, true, 0) { [weak self] _, stage in
            MainActor.assumeIsolated {
                guard let self else { return }
                let time = CACurrentMediaTime()
                if stage == .afterWaiting { self.started = time }
                if stage == .beforeWaiting, let began = self.started {
                    self.intervals.append(MainWork(start: began, finish: time))
                    self.started = nil
                }
            }
        }
        self.observer = observer
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    }

    func stop() {
        if let observer { CFRunLoopObserverInvalidate(observer) }
        observer = nil
    }
}

@MainActor enum BenchmarkRun {
    static func run(_ arguments: [String]) throws {
        let (options, output) = try BenchmarkOptions.parse(arguments)
        guard !FileManager.default.fileExists(atPath: output.path) else { throw BenchmarkError.outputExists }
        try FileManager.default.createDirectory(
            at: output.deletingLastPathComponent(), withIntermediateDirectories: true)
        // Suppress normal launch activation before creating the click-through panel.
        // Prohibited also prevents ordering windows, so switch to accessory once launched.
        NSApp.setActivationPolicy(.prohibited)
        NSApp.finishLaunching()
        NSApp.setActivationPolicy(.accessory)
        // Allow the previous policy’s deferred window hides to finish before ordering.
        pump(until: CACurrentMediaTime() + 0.15) { false }
        if NSApp.isHidden { NSApp.unhideWithoutActivation() }
        guard !NSApp.isActive else { throw BenchmarkError.unsafeInput }
        guard let screen = NSScreen.screens.max(by: { $0.maximumFramesPerSecond < $1.maximumFramesPerSecond })
        else { throw BenchmarkError.missingDisplay }
        let visible = screen.visibleFrame
        let width = min(752, visible.width - 40)
        let height = min(728, visible.height - 40)
        let rect = CGRect(x: visible.maxX - width - 16, y: visible.minY + 16, width: width, height: height)
        let panel = NSPanel(
            contentRect: rect, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        panel.isFloatingPanel = false
        panel.hidesOnDeactivate = false
        panel.ignoresMouseEvents = true
        panel.isExcludedFromWindowsMenu = true
        panel.level = .normal
        panel.collectionBehavior = [.transient, .ignoresCycle]
        panel.title = "Lil Code transcript measurement"
        let view = StressScene(agents: options.agents, measured: true, caching: options.caching)
        panel.contentView = view
        panel.setFrame(rect, display: false)
        defer {
            view.tearDown()
            panel.orderOut(nil)
            panel.close()
        }
        view.needsLayout = true
        view.layoutSubtreeIfNeeded()
        panel.orderFrontRegardless()
        view.canvas.attachDisplay()
        pump(until: CACurrentMediaTime() + 6) {
            // A deferred hide from launch can still reach the newly created
            // panel. Restore only this panel, without making it key.
            if !panel.isVisible && !NSApp.isHidden && !NSApp.isActive { panel.orderFrontRegardless() }
            return view.canvas.prepared?.imageLoaded == true && view.canvas.prepared?.texture != nil
                && panel.occlusionState.contains(.visible)
        }
        if let error = view.canvas.displayError { throw error }
        guard let presenter = view.canvas.presenter, let source = view.source, let pipeline = view.pipeline,
            let ready = view.canvas.prepared, panel.isVisible, panel.occlusionState.contains(.visible)
        else {
            print(
                "Panel visible", panel.isVisible, "occluded", !panel.occlusionState.contains(.visible),
                "active", NSApp.isActive, "display link", view.canvas.presenter != nil, "frame",
                view.canvas.prepared != nil,
                "icon", view.canvas.prepared?.imageLoaded == true)
            throw BenchmarkError.missingPanel
        }
        guard ready.nativeSyntax else { throw BenchmarkError.missingHighlights }
        guard ready.imageLoaded else { throw BenchmarkError.missingIcon }
        let input = BenchmarkInput(view: view, panel: panel)
        defer { input.stop() }
        let hz = panel.screen?.maximumFramesPerSecond ?? screen.maximumFramesPerSecond
        let scale = panel.backingScaleFactor
        let origin = CACurrentMediaTime() + 0.3
        let start = origin + Double(options.warmup)
        let end = start + Double(options.duration)
        let trace = PresentationTrace(capacity: (options.duration + options.warmup + 2) * max(hz, 120))
        presenter.trace = trace
        let observer = MainLoopObserver()
        observer.start()
        defer { observer.stop() }
        var adoption = [MainWork]()
        var resizes = [ViewportResize]()
        view.onResize = { resizes.append($0) }
        view.onFrameCost = { began, finish in adoption.append(MainWork(start: began, finish: finish)) }
        try input.start(at: origin, count: options.edits)
        view.startMeasurement(at: origin, ticks: options.ticks)
        var memory = [MemoryReading.current()]
        var nextMemory = origin
        print(
            "Local streams", options.agents, "display", hz, "Hz, warm-up", options.warmup, "s, interval",
            options.duration, "s")
        fflush(nil)
        pump(until: end + 0.6) {
            let time = CACurrentMediaTime()
            if time >= nextMemory {
                memory.append(.current())
                nextMemory += 0.5
            }
            return input.rejected
        }
        observer.stop()
        input.stop()
        source.stop()
        view.canvas.stopDisplay()
        presenter.drain()
        pump(until: CACurrentMediaTime() + 0.25) { false }
        let isolated = input.isolated && !input.rejected
        panel.orderOut(nil)
        let (pipelineAudit, text) = pipeline.audit()
        let audit = source.audit(ticks: options.ticks, rendered: text)
        let snapshot = trace.snapshot()
        let actual = view.composer.editor.string
        var report = BenchmarkReport(
            options: options, screenHz: hz, scale: scale, start: start, end: end, stream: audit,
            pipeline: pipelineAudit, edits: input.records, expectedCharacters: input.expected.count,
            actualCharacters: actual.count,
            draftMatches: actual == input.expected && view.composer.draft() == input.expected,
            isolated: isolated, mainWork: observer.intervals, adoption: adoption, resizes: resizes, memory: memory,
            drawables: snapshot.records,
            peakInflight: snapshot.peak, imageLoaded: ready.imageLoaded, nativeSyntax: ready.nativeSyntax)
        report.evaluate()
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        try encoder.encode(report).write(to: output, options: .withoutOverwriting)
        print("Output", output.path)
        print(
            "Presented", report.cadence.shown, "frames,", report.cadence.framesPerSecond, "fps, p99",
            report.cadence.intervalsMS.p99 ?? -1,
            "ms, worst", report.cadence.intervalsMS.worst ?? -1, "ms, >12.5 ms",
            report.cadence.longIntervalsMS.count)
        print(
            "Visible revisions", report.latency.displayedRevisions, "of", options.duration * LocalStream.rate,
            "edits", report.latency.completedEdits, "validation", report.validationFailures)
        fflush(nil)
        if !report.validationFailures.isEmpty { throw BenchmarkError.failedValidation }
    }

    private static func pump(until deadline: Double, done: () -> Bool) {
        while CACurrentMediaTime() < deadline && !done() {
            autoreleasepool {
                if let event = NSApp.nextEvent(
                    matching: .any, until: Date(timeIntervalSinceNow: 0.01), inMode: .default, dequeue: true)
                {
                    NSApp.sendEvent(event)
                }
                NSApp.updateWindows()
            }
        }
    }
}
