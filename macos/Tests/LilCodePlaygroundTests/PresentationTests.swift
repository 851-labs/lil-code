import AppKit
import LilCodeTranscript
import Testing

@testable import LilCodePlayground

@Test func benchmarkDefaultsRequireASustainedRun() throws {
    let args = ["--benchmark", "test.json"]
    let (run, url) = try BenchmarkOptions.parse(args)
    #expect(run.agents == 500 && run.duration == 60 && run.warmup == 5)
    #expect(run.caching && !run.smoke && run.ticks == 1300 && run.edits == 520)
    #expect(url.lastPathComponent == "test.json")
    let control = try BenchmarkOptions.parse(args + ["--agents", "5", "--no-cache", "--smoke"]).0
    #expect(control.agents == 5 && control.smoke && !control.caching)
    #expect(control.ticks == 120 && control.edits == 48)
    for invalid in [["--duration", "59"], ["--agents", "50"], ["--warmup", "0"], ["--agents"], ["--unknown"]] {
        #expect(throws: BenchmarkError.usage) { try BenchmarkOptions.parse(args + invalid) }
    }
    #expect(throws: BenchmarkError.usage) { try BenchmarkOptions.parse(["--benchmark", "report.csv"]) }
}

@Test func timingsUseNearestRanksAndPreserveEmptySeries() {
    let values = Timing((1...100).reversed().map { Double($0) })
    #expect(values.p50 == 50 && values.p95 == 95 && values.p99 == 99 && values.worst == 100)
    #expect(Timing([]).p50 == nil && Timing([]).samples == 0)
    #expect(Timing.gaps([0, 0.5, 1.25]) == [500, 750])
}

private func sample(_ id: Int, _ time: Double?, y: Double, live: Double? = 25, visible: Bool = true)
    -> DrawableRecord
{
    DrawableRecord(
        sequence: id, revision: 1, received: 5, rendered: 5,
        callback: 5.01 + Double(id) * 0.01, target: 5.03 + Double(id) * 0.01,
        viewportWidth: 640, viewportHeight: 400, scrollY: y, stripY: y,
        liveLineY: live, liveLineHeight: 16, visibleContent: ["code"], occluded: !visible,
        committed: 5.02 + Double(id) * 0.01, presented: time, inkSample: 777)
}

@Test func presentationDistinguishesDroppedMissingAndDuplicateFrames() {
    var skipped = sample(5, nil, y: 30)
    skipped.committed = nil
    skipped.skipped = "busy"
    let rows = [
        sample(0, 5.02, y: 2), sample(1, 5.02, y: 3), sample(2, 5.028, y: 9),
        sample(3, 0, y: 17), sample(4, nil, y: 20), skipped,
        sample(6, 5.078, y: 1, live: 395), sample(7, 5.09, y: 12, live: nil, visible: false),
        sample(8, 5.10, y: 15, live: -1),
    ]
    let observed = PresentationWindow(drawables: rows, window: 5..<6, screenHz: 120, scale: 2)
    let cadence = observed.cadence
    #expect(observed.presented.map(\.sequence) == [1, 2, 6, 7, 8])
    #expect(cadence.callbacks == 9 && cadence.shown == 5)
    #expect(cadence.duplicates == 1 && cadence.zeroPresentations == 1)
    #expect(cadence.missingPresentationCallbacks == 1 && cadence.skippedSubmissions == 1)
    #expect(cadence.occludedCallbacks == 1 && cadence.framesWithoutTail == 3)
    #expect(cadence.longIntervalsMS.count == 1 && cadence.intervalsMS.samples == 4)
    #expect(cadence.reverseIntervals == 1 && cadence.screenBudgetMisses == 115)
}

@Test func repeatedContentCannotPassAsScrolling() {
    let unchanged = (0..<120).map { i in sample(i, 5.001 + Double(i) / 120, y: 8) }
    let result = PresentationWindow(drawables: unchanged, window: 5..<6, screenHz: 120, scale: 2)
    #expect(result.cadence.framesPerSecond == 120)
    #expect(result.cadence.movingIntervals == 0 && result.cadence.distinctPositions == 1)
    #expect(result.cadence.distinctInkSamples == 1 && result.cadence.visibleRevisionChanges == 0)
    #expect(result.cadence.longestStationaryMS > 980)
}

@MainActor @Test func motionKeepsLiveInkInTheViewport() async throws {
    _ = NSApplication.shared
    let pipeline = TranscriptPipeline(
        theme: TranscriptTheme(appearance: NSAppearance(named: .darkAqua)!), available: {})
    defer { pipeline.stop() }
    pipeline.resize(RenderSettings(size: CGSize(width: 740, height: 536), scale: 2, overscan: 264, caching: true))
    var prepared: PreparedTranscript?
    for _ in 0..<180 {
        prepared = pipeline.take()
        if prepared != nil { break }
        try await Task.sleep(for: .milliseconds(12))
    }
    let frame = try #require(prepared?.frame)
    let line = try #require(frame.liveInk)
    var motion = ScrollMotion()
    motion.epoch = 10
    var positions = [CGFloat]()
    for step in 0..<180 {
        let y = motion.position(frame: frame, manual: 42, target: 10 + Double(step) / 120)
        #expect(y >= frame.origin && y <= frame.upperLimit)
        #expect(line.minY >= y && line.maxY <= y + frame.viewport.height)
        positions.append(y)
    }
    #expect(positions.max()! - positions.min()! > 100)
    motion.epoch = nil
    #expect(motion.position(frame: frame, manual: 42, target: 15) == 42)
}

@MainActor @Test func editorWrappingKeepsTheBackingWithoutChangingViewportScale() {
    let initial = CGSize(width: 752, height: 536)
    let backing = TranscriptPresenter.backingSize(viewport: initial, scale: 2, previous: .zero)
    #expect(backing == CGSize(width: 1504, height: 1072))
    for height in [526, 510, 494, 536] {
        let viewport = CGSize(width: 752, height: CGFloat(height))
        #expect(TranscriptPresenter.backingSize(viewport: viewport, scale: 2, previous: backing) == backing)
    }
    // The retained area stays bounded and follows real window or display changes.
    #expect(
        TranscriptPresenter.backingSize(viewport: CGSize(width: 752, height: 250), scale: 2, previous: backing)
            .height == 500)
    #expect(
        TranscriptPresenter.backingSize(viewport: CGSize(width: 760, height: 516), scale: 2, previous: backing)
            == CGSize(width: 1520, height: 1032))
    #expect(TranscriptPresenter.backingSize(viewport: initial, scale: 1, previous: backing) == initial)
    #expect(
        TranscriptPresenter.backingSize(viewport: CGSize(width: 752, height: 700), scale: 2, previous: backing)
            .height == 1400)
}

@Test func resizeMeasuresTheActualNewScreenHeight() {
    var first = sample(0, 5.012, y: 10)
    first.surfaceHeightPixels = 840
    first.sampled = 5.01
    var second = sample(1, 5.022, y: 20)
    second.surfaceHeightPixels = 840
    second.sampled = 5.015
    var observation = ViewportResize(
        start: 5.011, editorPlaced: 5.0114, canvasPlaced: 5.0117, configured: 5.012, before: 420, after: 400,
        editorHeight: 120, editorUTF16: 45)
    observation.measure(
        mainWork: [MainWork(start: 5.01, finish: 5.013)],
        edits: [
            InputRecord(sequence: 43, due: 5.01, began: 5.01, edited: 5.011, actualUTF16: 45, matched: true)
        ], frames: [first, second])
    #expect(observation.edit == 43 && observation.onscreen == second.presented)
    #expect(observation.surfaceHeightPixels == 840)
    #expect(abs((observation.longestGapWithin50MS ?? 0) - 10) < 0.001)
    #expect(abs((observation.mainBusyMS ?? 0) - 3) < 0.001)
    #expect(abs((observation.gapIntoResizeMS ?? 0) - 10) < 0.001)
}

@Test func resizeAccountsForAGapThatEndsOutsideTheWindow() {
    var before = sample(0, 5.029, y: 12)
    before.preparedHeight = 416
    before.sampled = 5.006
    var after = sample(1, 5.062, y: 16)
    after.preparedHeight = 400
    after.sampled = 5.039
    var observation = ViewportResize(
        start: 5.001, editorPlaced: 5.0011, canvasPlaced: 5.0012, configured: 5.0013, before: 416,
        after: 400, editorHeight: 140, editorUTF16: 216)
    observation.measure(mainWork: [], edits: [], frames: [before, after, sample(2, 5.2, y: 20)])
    #expect(observation.firstClippedPresentation == before.presented)
    #expect(observation.onscreen == after.presented)
    #expect(abs((observation.longestGapWithin50MS ?? 0) - 33) < 0.001)
    #expect(abs((observation.gapIntoResizeMS ?? 0) - 33) < 0.001)
}

@Test func skippedPulsesCannotReorderTheCallbackTimeline() {
    let older = sample(0, 5.031, y: 10)
    var skipped = sample(1, nil, y: 20)
    skipped.committed = nil
    skipped.skipped = "encoder busy"
    let newest = sample(2, 5.043, y: 31)
    let window = PresentationWindow(
        drawables: [skipped, older, newest], window: 5..<6, screenHz: 120, scale: 2)
    #expect(window.callbacks.map(\.sequence) == [0, 1, 2])
    #expect(window.cadence.skippedSubmissions == 1)
    #expect(abs((window.cadence.callbackIntervalsMS.p50 ?? 0) - 10) < 0.001)
}

@MainActor @Test func aHiddenPresenterCanShutDownBeforeItsFirstRefresh() async throws {
    _ = NSApplication.shared
    guard MTLCreateSystemDefaultDevice() != nil else { return }
    let window = NSPanel(
        contentRect: NSRect(x: 0, y: 0, width: 752, height: 536),
        styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    defer { window.close() }
    let canvas = TranscriptCanvas()
    window.contentView = canvas
    for turn in 0..<4 {
        weak var monitor: TranscriptClock?
        do {
            let clock = try TranscriptClock(canvas: canvas)
            monitor = clock
            clock.rate(120)
            clock.setMotion(epoch: 0)
            if turn.isMultiple(of: 2) { try await Task.sleep(for: .milliseconds(8)) }
            clock.stop()
            clock.drain()
        }
        for _ in 0..<40 where monitor != nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(monitor == nil)
    }
}
