import Foundation

/// Nearest-rank percentiles. Empty series have nil statistics, never a false zero.
struct Timing: Codable, Sendable {
    let samples: Int
    let p50: Double?
    let p95: Double?
    let p99: Double?
    let worst: Double?

    init(_ milliseconds: [Double]) {
        let sorted = milliseconds.sorted()
        func value(_ q: Double) -> Double? {
            sorted.isEmpty ? nil : sorted[Int(ceil(Double(sorted.count) * q)) - 1]
        }
        samples = sorted.count
        p50 = value(0.50)
        p95 = value(0.95)
        p99 = value(0.99)
        worst = sorted.last
    }

    static func gaps(_ times: [Double]) -> [Double] {
        zip(times, times.dropFirst()).map { ($1 - $0) * 1000 }
    }
}

struct Cadence: Codable, Sendable {
    var shown = 0
    var framesPerSecond = 0.0
    var intervalsMS = Timing([])
    var callbackIntervalsMS = Timing([])
    var longIntervalsMS = [Double]()
    var duplicates = 0
    var zeroPresentations = 0
    var missingPresentationCallbacks = 0
    var skippedSubmissions = 0
    var occludedCallbacks = 0
    var gpuErrors = 0
    var screenBudgetMisses = 0
    var callbacks = 0
    var movingIntervals = 0
    var movingWithinSameRevision = 0
    var reverseIntervals = 0
    var longestStationaryMS = 0.0
    var maxBoundaryGapMS = 0.0
    var visibleRevisionChanges = 0
    var distinctPositions = 0
    var framesWithoutTail = 0
    var distinctInkSamples = 0
    var contentTypes = [String]()
    var target120Hz = false
    var exact120Hz = false
}

struct PresentationWindow {
    let callbacks: [DrawableRecord]
    let presented: [DrawableRecord]
    private(set) var cadence = Cadence()

    init(drawables: [DrawableRecord], window: Range<Double>, screenHz: Int, scale: Double) {
        callbacks = drawables.filter { window.contains($0.callback) }.sorted { $0.callback < $1.callback }
        let observed = drawables.filter { ($0.presented ?? 0) > 0 }.sorted {
            ($0.presented!, $0.sequence) < ($1.presented!, $1.sequence)
        }
        // One refresh cannot show two different surfaces from the same layer.
        // If timestamps tie, only the final submission can earn credit.
        var unique = [DrawableRecord]()
        for record in observed {
            if let last = unique.last, last.presented == record.presented {
                if window.contains(record.presented!) { cadence.duplicates += 1 }
                unique.removeLast()
            }
            unique.append(record)
        }
        presented = unique
        let shown = presented.filter { window.contains($0.presented!) }
        let times = shown.compactMap(\.presented)
        let intervals = Timing.gaps(times)
        cadence.shown = shown.count
        cadence.framesPerSecond = Double(shown.count) / (window.upperBound - window.lowerBound)
        cadence.intervalsMS = Timing(intervals)
        cadence.callbackIntervalsMS = Timing(Timing.gaps(callbacks.map(\.callback)))
        cadence.longIntervalsMS = intervals.filter { $0 > 12.5 }
        cadence.zeroPresentations = callbacks.filter { $0.presented == 0 }.count
        cadence.missingPresentationCallbacks =
            callbacks.filter { $0.committed != nil && $0.presented == nil }.count
        cadence.skippedSubmissions = callbacks.filter { $0.committed == nil }.count
        cadence.gpuErrors = callbacks.filter { $0.gpuError }.count
        cadence.occludedCallbacks = callbacks.filter { $0.occluded }.count
        cadence.callbacks = callbacks.count
        cadence.screenBudgetMisses = max(
            0, Int(((window.upperBound - window.lowerBound) * Double(min(screenHz, 120))).rounded()) - shown.count)
        var lastMovement = times.first ?? window.lowerBound
        for (a, b) in zip(shown, shown.dropFirst()) {
            if abs(a.scrollY - b.scrollY) * scale >= 0.5 {
                cadence.movingIntervals += 1
                if a.revision == b.revision && abs(a.stripY - b.stripY) * scale >= 0.5 {
                    cadence.movingWithinSameRevision += 1
                }
                if b.scrollY < a.scrollY { cadence.reverseIntervals += 1 }
                lastMovement = b.presented!
            } else {
                cadence.longestStationaryMS = max(
                    cadence.longestStationaryMS, (b.presented! - lastMovement) * 1000)
            }
        }
        cadence.framesWithoutTail = shown.filter { !$0.tailVisible || $0.inkSample == nil }.count
        cadence.distinctInkSamples = Set(shown.compactMap(\.inkSample)).count
        cadence.contentTypes = Set(shown.flatMap(\.visibleContent)).sorted()
        cadence.visibleRevisionChanges =
            zip(shown, shown.dropFirst()).filter { $0.revision != $1.revision && $0.inkSample != $1.inkSample }
            .count
        cadence.distinctPositions = Set(shown.map { ($0.scrollY * scale).rounded() }).count
        cadence.maxBoundaryGapMS =
            max(
                (times.first ?? window.upperBound) - window.lowerBound,
                window.upperBound - (times.last ?? window.lowerBound)) * 1000
    }
}

struct Latency: Codable, Sendable {
    var displayCallbackWorkMS = Timing([])
    var encodeWorkMS = Timing([])
    var drawableWaitMS = Timing([])
    var peakPendingRequests = 0
    var callbackToSampleMS = Timing([])
    var sampleToCommitMS = Timing([])
    var commitToScreenMS = Timing([])
    var frameAdoptionMS = Timing([])
    var mainRunLoopBusyMS = Timing([])
    var gpuMS = Timing([])
    var editCallMS = Timing([])
    var editSchedulingMS = Timing([])
    var editToNextTranscriptPresentationProxyMS = Timing([])
    var receiptToVisibleTailMS = Timing([])
    var sourceSchedulingMS = Timing([])
    var burstWorkMS = Timing([])
    var replyPreparationMS = Timing([])
    var rasterMS = Timing([])
    var displayedRevisions = 0
    var undrawnRevisions = [Int]()
    var completedEdits = 0
    var maxRebuiltReplyBlocks = 0
    var maxMountedRows = 0
    var maxRetainedLines = 0
    var maxDrawnLines = 0
    var maxShapedLines = 0
    var coloredFrames = 0
    var peakFootprintBytes: UInt64 = 0
    var startingFootprintBytes: UInt64 = 0
    var endingFootprintBytes: UInt64 = 0
}

struct BenchmarkReport: Encodable {
    let version = 4
    let method =
        "Seconds use the Core Animation host clock. Drawable presentedTime is the real full transcript. An editor insertion is an AppKit edit call. Its next transcript presentation is a proxy for timing only, not proof that the separate editor layer was presented."
    let options: BenchmarkOptions
    let screenHz: Int
    let scale: Double
    let start: Double
    let end: Double
    let stream: SourceAudit
    let pipeline: PipelineAudit
    let edits: [InputRecord]
    let expectedCharacters: Int
    let actualCharacters: Int
    let draftMatches: Bool
    let isolated: Bool
    let mainWork: [MainWork]
    let adoption: [MainWork]
    var resizes: [ViewportResize]
    let memory: [MemoryReading]
    let drawables: [DrawableRecord]
    let peakInflight: Int
    let imageLoaded: Bool
    let nativeSyntax: Bool
    var cadence = Cadence()
    var latency = Latency()
    var validationFailures = [String]()

    mutating func evaluate() {
        cadence = Cadence()
        latency = Latency()
        validationFailures = []
        let window = start..<end
        let timeline = PresentationWindow(drawables: drawables, window: window, screenHz: screenHz, scale: scale)
        cadence = timeline.cadence
        let callbacks = timeline.callbacks
        let presented = timeline.presented
        latency.displayCallbackWorkMS = Timing(
            callbacks.compactMap { sample in sample.scheduled.map { ($0 - sample.callback) * 1000 } })
        latency.peakPendingRequests = callbacks.compactMap(\.pending).max() ?? 0
        latency.drawableWaitMS = Timing(
            callbacks.compactMap { sample in
                guard let start = sample.acquiring, let sampled = sample.sampled else { return nil }
                return (sampled - start) * 1000
            })
        latency.encodeWorkMS = Timing(
            callbacks.compactMap { sample in
                guard let sampled = sample.sampled, let encoded = sample.encoded else { return nil }
                return (encoded - sampled) * 1000
            })
        latency.callbackToSampleMS = Timing(
            callbacks.compactMap { sample in sample.sampled.map { ($0 - sample.callback) * 1000 } })
        latency.sampleToCommitMS = Timing(
            callbacks.compactMap { sample in
                guard let sampled = sample.sampled, let committed = sample.committed else { return nil }
                return (committed - sampled) * 1000
            })
        latency.commitToScreenMS = Timing(shownPresentationDelays(timeline.presented, window: window))
        latency.frameAdoptionMS = Timing(adoption.filter { window.contains($0.start) }.map(\.ms))
        latency.mainRunLoopBusyMS = Timing(mainWork.filter { window.contains($0.start) }.map(\.ms))
        latency.gpuMS = Timing(callbacks.compactMap(\.gpuMS))
        for i in resizes.indices { resizes[i].measure(mainWork: mainWork, edits: edits, frames: presented) }
        analyzeEditing(presented)
        analyzeStreaming(presented)
        validate()
        cadence.target120Hz =
            !options.smoke && validationFailures.isEmpty && screenHz >= 120
            && cadence.framesPerSecond >= 119
            && (cadence.intervalsMS.p99 ?? .infinity) < 10
            && (latency.mainRunLoopBusyMS.p99 ?? .infinity) < 2
            && (latency.displayCallbackWorkMS.p99 ?? .infinity) < 2
            && (latency.receiptToVisibleTailMS.p95 ?? .infinity) < 33
        cadence.exact120Hz =
            cadence.target120Hz && cadence.longIntervalsMS.isEmpty
            && cadence.zeroPresentations == 0 && cadence.missingPresentationCallbacks == 0
            && cadence.maxBoundaryGapMS < 10 && latency.undrawnRevisions.isEmpty
            && cadence.skippedSubmissions == 0 && cadence.duplicates == 0 && cadence.screenBudgetMisses == 0
    }

    private func shownPresentationDelays(_ presented: [DrawableRecord], window: Range<Double>) -> [Double] {
        presented.compactMap { value in
            guard let time = value.presented, window.contains(time), let committed = value.committed else {
                return nil
            }
            return (time - committed) * 1000
        }
    }

    private mutating func analyzeEditing(_ presented: [DrawableRecord]) {
        let measured = edits.filter { $0.due > start && $0.due <= end }
        latency.completedEdits = measured.count
        latency.editCallMS = Timing(measured.map { ($0.edited - $0.began) * 1000 })
        latency.editSchedulingMS = Timing(measured.map { max(0, $0.began - $0.due) * 1000 })
        var proxy = [Double]()
        var cursor = 0
        for edit in measured {
            while cursor < presented.count
                && (presented[cursor].sampled ?? presented[cursor].callback) < edit.edited
            { cursor += 1 }
            if cursor < presented.count, let time = presented[cursor].presented {
                proxy.append((time - edit.edited) * 1000)
            }
        }
        latency.editToNextTranscriptPresentationProxyMS = Timing(proxy)
    }

    private mutating func analyzeStreaming(_ presented: [DrawableRecord]) {
        let measurements = pipeline.records.filter { $0.started >= start && $0.started < end }
        latency.replyPreparationMS = Timing(measurements.map { ($0.parsed - $0.started) * 1000 })
        latency.rasterMS = Timing(measurements.map { ($0.finished - $0.parsed) * 1000 })
        latency.maxRebuiltReplyBlocks = measurements.map(\.rebuiltReplyBlocks).max() ?? 0
        latency.maxMountedRows = measurements.map(\.metrics.mountedBlocks).max() ?? 0
        latency.maxRetainedLines = measurements.map(\.metrics.retainedLines).max() ?? 0
        latency.maxDrawnLines = measurements.map(\.metrics.drawnLines).max() ?? 0
        latency.maxShapedLines = measurements.map(\.metrics.shapedLines).max() ?? 0
        latency.coloredFrames = measurements.filter { $0.metrics.coloredSpans > 0 }.count
        let readings = memory.filter { $0.time >= start && $0.time <= end }
        latency.peakFootprintBytes = readings.map(\.footprintBytes).max() ?? 0
        latency.startingFootprintBytes = readings.first?.footprintBytes ?? 0
        latency.endingFootprintBytes = readings.last?.footprintBytes ?? 0
        let firstRevision = options.warmup * LocalStream.rate
        let receipts = stream.receipts.filter { $0.revision > firstRevision && $0.revision <= options.ticks }
        latency.sourceSchedulingMS = Timing(receipts.map { max(0, $0.began - $0.scheduled) * 1000 })
        latency.burstWorkMS = Timing(receipts.map { ($0.received - $0.began) * 1000 })
        var first = [Int: Double]()
        for value in presented where !value.occluded && value.tailVisible && value.inkSample != nil {
            if first[value.revision] == nil { first[value.revision] = value.presented }
        }
        var samples = [Double]()
        for event in receipts {
            if let visible = first[event.revision], visible >= event.received {
                samples.append((visible - event.received) * 1000)
            } else {
                latency.undrawnRevisions.append(event.revision)
            }
        }
        latency.displayedRevisions = samples.count
        latency.receiptToVisibleTailMS = Timing(samples)
    }

    private mutating func validate() {
        func check(_ value: Bool, _ message: String) {
            if !value { validationFailures.append(message) }
        }
        check(stream.intact && pipeline.verifiedFinalReply, "source or final rendered reply differed")
        check(
            edits.count == options.edits && edits.allSatisfy(\.matched) && draftMatches
                && expectedCharacters == actualCharacters, "typed text differed")
        check(isolated, "editor isolation was interrupted")
        check(
            imageLoaded && nativeSyntax && latency.coloredFrames > 0, "incomplete image or highlighting workload")
        check(pipeline.records.allSatisfy { $0.metrics.syntaxFailures == 0 }, "lexer failures")
        check(pipeline.renderErrors == 0 && cadence.gpuErrors == 0, "render errors")
        check(cadence.shown > 0 && cadence.occludedCallbacks == 0, "window unavailable or occluded")
        check(
            cadence.framesWithoutTail == 0 && cadence.distinctInkSamples >= 8, "live pixels missing or unchanged")
        check(
            cadence.movingIntervals > Int(Double(cadence.shown) * 0.92)
                && cadence.movingWithinSameRevision > cadence.shown / 2
                && cadence.reverseIntervals > 0 && cadence.distinctPositions > 100,
            "transcript did not move continuously")
        check(
            cadence.contentTypes == ["code", "custom", "image", "markdown", "tool"], "mixed content was incomplete"
        )
        check(
            latency.displayedRevisions >= Int(Double(options.duration * LocalStream.rate) * 0.98),
            "too few visible updates")
        check(cadence.visibleRevisionChanges >= options.duration * 8, "insufficient new line pixels")
        check(!latency.undrawnRevisions.contains(options.ticks), "the last update did not reach the display")
        check(latency.completedEdits == options.duration * BenchmarkInput.rate, "measured input incomplete")
        check(options.smoke || !resizes.isEmpty, "typing did not resize the transcript")
        check(
            resizes.allSatisfy { $0.onscreen != nil && $0.gapIntoResizeMS != nil },
            "a viewport change did not reach the screen")
        check(
            latency.peakPendingRequests > 0 && latency.peakPendingRequests <= TranscriptClock.limit,
            "unbounded or absent display requests")
        check(latency.peakFootprintBytes > 0, "no memory samples")
    }
}
