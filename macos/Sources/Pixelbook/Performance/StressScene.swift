import AppKit
import LilCodeClient
import LilCodeTranscript
import LilCodeUI
import QuartzCore

extension ComponentStory {
    static let stress = ComponentStory(
        "transcript-stress", "Transcript Stress Test", "speedometer",
        "Start the streams, type a draft and scroll. Click a tool to expand it. Latest returns to live output.",
        variants: StressScene.counts.map { $0 == 1 ? "1 stream" : "\($0) streams" }
    ) { variant in
        let view = StressScene(agents: StressScene.counts[variant])
        let sample = ComponentExample(view, widths: 480...1024, resettable: true) { _, available in
            min(850, max(416, available))
        }
        sample.stop = { [weak view] in view?.tearDown() }
        return sample
    }
}

/// The interactive example and the optional measured run share these views,
/// the worker, native editing, fixtures and stream source.
final class StressScene: Surface {
    static let counts = [500, 5, 1]
    private(set) var agents: Int
    let canvas = TranscriptCanvas()
    let composer = ComponentStory.composerExample()
    let startButton = NSButton(title: "Start", target: nil, action: nil)
    let resetButton = NSButton(title: "Reset", target: nil, action: nil)
    let destinations = NSSegmentedControl(
        labels: ["History", "10k lines", "Latest"], trackingMode: .selectOne, target: nil, action: nil)
    let cacheSwitch = NSSwitch()
    let scrollSwitch = NSSwitch()
    private let scrollTitle = Chrome.label("Auto Scroll", 12, color: .secondaryLabelColor)
    private let cacheTitle = Chrome.label("Cache", 12, color: .secondaryLabelColor)
    private let status = Chrome.label("Preparing transcript…", 12, color: .secondaryLabelColor)
    private let rule = Chrome.separator()
    private(set) var pipeline: TranscriptPipeline?
    private(set) var source: StreamSource?
    private(set) var running = false
    private(set) var generation = 0
    private var settings: RenderSettings?
    private var retired = false
    private var lastStatus: Double = 0
    private let measured: Bool
    var onFrameCost: ((Double, Double) -> Void)?
    var onResize: ((ViewportResize) -> Void)?

    init(agents: Int, measured: Bool = false, caching: Bool = true) {
        self.agents = agents
        self.measured = measured
        super.init(.textBackgroundColor)
        startButton.target = self
        startButton.action = #selector(toggleRun)
        resetButton.target = self
        resetButton.action = #selector(reset)
        destinations.target = self
        destinations.action = #selector(navigate)
        destinations.setAccessibilityLabel("Jump to")
        cacheSwitch.state = caching ? .on : .off
        cacheSwitch.controlSize = .small
        cacheSwitch.setAccessibilityLabel("Reuse unchanged blocks and visible line layouts")
        cacheSwitch.target = self
        cacheSwitch.action = #selector(setCache)
        scrollSwitch.setAccessibilityLabel("Automatically scroll with live output")
        scrollSwitch.controlSize = .small
        scrollSwitch.target = self
        scrollSwitch.action = #selector(setScrolling)
        canvas.onManual = { [weak self] in self?.endScrolling(holdPosition: true) }
        for control in [startButton as NSControl, resetButton, destinations, cacheSwitch, scrollSwitch] {
            control.isEnabled = !measured
        }
        add(
            canvas, rule, startButton, resetButton, destinations, cacheSwitch, cacheTitle, status, scrollTitle,
            scrollSwitch,
            composer.sample.view)
        composer.sample.needsMeasurement = { [weak self] in self?.needsLayout = true }
    }
    required init?(coder: NSCoder) { nil }

    override func layout() {
        super.layout()
        guard !retired, bounds.width >= 320, bounds.height >= 250 else { return }
        let start = CACurrentMediaTime()
        let oldHeight = canvas.bounds.height
        let w = bounds.width
        let h = bounds.height
        startButton.place(12, 10, 77, 28)
        resetButton.place(95, 10, 65, 28)
        destinations.place(170, 10, min(260, w - 278), 28)
        cacheSwitch.place(w - 53, 13, 36, 22)
        cacheTitle.place(w - 98, 15, 44, 18)
        scrollSwitch.place(w - 53, 40, 36, 22)
        scrollTitle.place(w - 128, 42, 72, 18)
        status.place(18, 42, w - 155, 18)
        rule.place(0, 66, w, 1)
        let width = min(760, w - 28)
        let editorHeight = composer.sample.height(width: width, available: h - 120)
        composer.sample.view.place((w - width) / 2, h - 12 - editorHeight, width, editorHeight)
        let editorPlaced = CACurrentMediaTime()
        canvas.place(0, 67, w, max(64, composer.sample.view.frame.minY - 76))
        let canvasPlaced = CACurrentMediaTime()
        configure()
        if oldHeight != canvas.bounds.height {
            onResize?(
                ViewportResize(
                    start: start, editorPlaced: editorPlaced, canvasPlaced: canvasPlaced,
                    configured: CACurrentMediaTime(), before: oldHeight, after: canvas.bounds.height,
                    editorHeight: editorHeight, editorUTF16: composer.editor.string.utf16.count))
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        pipeline?.perform(.appearance(TranscriptTheme(appearance: effectiveAppearance)))
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        needsLayout = true
    }

    private func configure() {
        if pipeline == nil {
            generation += 1
            let key = generation
            let worker = TranscriptPipeline(theme: TranscriptTheme(appearance: effectiveAppearance)) {
                [weak self] in
                guard let self, generation == key, let frame = pipeline?.take() else { return }
                consume(frame)
            }
            pipeline = worker
            canvas.pipeline = worker
            source = StreamSource(agents: agents, sink: worker.submit) { [weak self] in
                DispatchQueue.main.async { [weak self] in
                    guard let self, generation == key else { return }
                    running = false
                    startButton.title = "Start"
                    if !measured { startButton.isEnabled = false }
                }
            }
            // Decode the local bundle's image after the first layout. An
            // unbundled SwiftPM preview still has AppKit's application icon.
            let fallback = NSImage(named: NSImage.applicationIconName)?.cgImage(
                forProposedRect: nil, context: nil, hints: nil)
            worker.loadImage(fallback: fallback, after: measured ? 0.65 : 0.4)
        }
        let scale = window?.backingScaleFactor ?? 2
        let next = RenderSettings(
            size: canvas.bounds.size, scale: scale, overscan: scrollSwitch.state == .on ? 264 : 108,
            caching: cacheSwitch.state == .on)
        if next.size != settings?.size || next.scale != settings?.scale || next.caching != settings?.caching
            || next.overscan != settings?.overscan
        {
            settings = next
            pipeline?.resize(next)
        }
    }

    private func consume(_ prepared: PreparedTranscript) {
        guard !retired else { return }
        let begin = CACurrentMediaTime()
        canvas.show(prepared)
        let zone = prepared.frame.following ? 2 : (prepared.frame.blocks.contains { $0.id == "fixture/1" } ? 1 : 0)
        if destinations.selectedSegment != zone { destinations.selectedSegment = zone }
        let now = CACurrentMediaTime()
        if !running || now - lastStatus > 0.25 {
            lastStatus = now
            let metrics = prepared.frame.metrics
            let plural = agents == 1 ? "stream" : "streams"
            let syntax = prepared.nativeSyntax ? "SourceHighlights" : "Plain text"
            let state =
                running
                ? "\(prepared.revision) updates"
                : (prepared.revision == 0 ? "Ready" : "Stopped at \(prepared.revision)")
            status.stringValue =
                "\(agents) local \(plural)   ·   \(state)   ·   \(metrics.mountedBlocks) \(metrics.mountedBlocks == 1 ? "row" : "rows")   ·   \(metrics.drawnLines) lines   ·   \(syntax)"
        }
        onFrameCost?(begin, CACurrentMediaTime())
    }

    @objc func toggleRun() {
        if running {
            running = false
            startButton.title = "Resume"
            let key = generation
            source?.stop { [weak self] in
                DispatchQueue.main.async { [weak self] in
                    guard let self, generation == key, !running, let frame = canvas.prepared else { return }
                    consume(frame)
                }
            }
        } else {
            running = true
            startButton.title = "Stop"
            source?.start()
        }
    }

    func beginScrolling(at time: Double = CACurrentMediaTime()) {
        scrollSwitch.state = .on
        pipeline?.perform(.follow)
        configure()
        canvas.setAutomatic(true, epoch: time)
    }

    private func endScrolling(holdPosition: Bool) {
        guard scrollSwitch.state == .on || canvas.presenter?.automatic == true else { return }
        let adjustment = canvas.top - (canvas.prepared?.frame.top ?? canvas.top)
        scrollSwitch.state = .off
        canvas.setAutomatic(false)
        if holdPosition { canvas.scroll(adjustment) }
        configure()
    }

    @objc private func setScrolling() {
        if scrollSwitch.state == .on { beginScrolling() } else { endScrolling(holdPosition: true) }
    }

    func startMeasurement(at time: Double, ticks: Int) {
        precondition(measured)
        beginScrolling(at: time)
        running = true
        startButton.title = "Running"
        source?.start(at: time, until: ticks)
    }

    func changeCount(to count: Int) {
        guard !measured, !retired, agents != count, Self.counts.contains(count) else { return }
        agents = count
        reset()
    }

    @objc func reset() {
        // Reset the generated data without changing the user's typed draft.
        scrollSwitch.state = .off
        canvas.setAutomatic(false)
        disposeSession()
        startButton.isEnabled = true
        startButton.title = "Start"
        status.stringValue = "Preparing transcript…"
        configure()
    }

    @objc private func setCache() { configure() }
    @objc private func navigate() {
        endScrolling(holdPosition: false)
        switch destinations.selectedSegment {
        case 0: pipeline?.perform(.jump(TextPosition("log/0", 0)))
        case 1: pipeline?.perform(.jump(MixedTranscript.middleOfFence))
        case 2: pipeline?.perform(.follow)
        default: break
        }
    }

    private func disposeSession() {
        generation += 1
        source?.stop()
        pipeline?.stop()
        source = nil
        pipeline = nil
        canvas.pipeline = nil
        settings = nil
        running = false
    }

    func tearDown() {
        retired = true
        canvas.stopDisplay()
        disposeSession()
        composer.sample.stop()
        onFrameCost = nil
        onResize = nil
    }
}
