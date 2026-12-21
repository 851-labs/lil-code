import AppKit
import LilCodeClient
import QuartzCore

struct ReadingRequest: Codable, Sendable {
    let scenario: ReadingCase
    let kind: VisitKind
    let quick: Bool
    let input: URL
    let directory: URL
}

/// Each cold open is a fresh process. Only the parent reads previous reports.
@MainActor final class ReadingVisit {
    let request: ReadingRequest
    let input: ReadingInput
    let playback: TranscriptPlayback
    let clock: ReadingClock
    let launch: Double
    let sampler: FootprintSampler
    var result: ReadingResult
    var trace = ReadingTrace()
    var scenario: ReadingCase { input.scenario }

    init(request: ReadingRequest, launch: Double) throws {
        self.request = request
        self.launch = launch
        sampler = FootprintSampler()
        input = try JSONDecoder().decode(ReadingInput.self, from: Data(contentsOf: request.input))
        guard input.scenario == request.scenario,
            let screen = NSScreen.screens.max(by: { $0.maximumFramesPerSecond < $1.maximumFramesPerSecond })
        else { throw ReadingError.message("Missing benchmark input or screen") }
        result = ReadingResult(scenario: input.scenario, kind: request.kind)
        result.values["dataReady"] = (CACurrentMediaTime() - launch) * 1000
        let selected = request.kind != .reopen && request.kind != .retention
        playback = TranscriptPlayback(input.turns, selected: selected, tools: input.scenario == .tools)
        let host = playback.window
        let visible = screen.visibleFrame
        host.appearance = NSAppearance(named: .aqua)
        host.setFrameOrigin(CGPoint(x: (visible.midX - 590).rounded(), y: (visible.midY - 400).rounded()))
        host.ignoresMouseEvents = true
        host.isExcludedFromWindowsMenu = true
        host.collectionBehavior = [.transient, .ignoresCycle]
        host.orderFrontRegardless()
        host.layoutIfNeeded()
        let hz = max(1, screen.maximumFramesPerSecond)
        clock = try ReadingClock(window: host, scroll: playback.scroll, hz: hz)
        result.values["hz"] = Double(hz)
        result.values["scale"] = host.backingScaleFactor
        result.values["viewport"] = playback.readingBounds.height
        if host.screen != screen || host.frame.width != 1180 || host.frame.height != 800 {
            result.invalid.append("Unexpected screen or window size")
        }
    }

    func waitForText() async throws {
        let deadline = CACurrentMediaTime() + 30
        while !playback.lastReplyReady || !playback.window.occlusionState.contains(.visible) {
            if CACurrentMediaTime() > deadline { throw ReadingError.message("Timed out opening the conversation") }
            try await Task.sleep(for: .milliseconds(1))
        }
    }

    func check(_ condition: Bool, _ problem: String) {
        if !condition && !result.failures.contains(problem) { result.failures.append(problem) }
    }

    func measure(_ key: String, action: () -> Void) async throws {
        let start = CACurrentMediaTime()
        action()
        playback.window.layoutIfNeeded()
        let presented = try await clock.present()
        result.values[key] = (presented - start) * 1000
    }

    func run() async throws {
        defer {
            clock.stop()
            playback.window.orderOut(nil)
            playback.window.close()
        }
        clock.start()
        do {
            try await checkpoints()
        } catch let failure as ReadingError {
            let reason = failure.localizedDescription
            if reason.hasPrefix("Timed out") {
                result.failures.append(reason)
            } else {
                result.invalid.append(reason)
            }
        }
        if clock.occluded { result.invalid.append("Window was obscured") }
        if clock.hot { result.invalid.append("System under thermal pressure") }
        trace.memory = sampler.stop()
        result.values["peakMiB"] = trace.memory.map { Double($0.footprintBytes) / 1_048_576 }.max()
        try JSONEncoder().encode(trace).write(
            to: request.directory.appendingPathComponent("trace.json"), options: .withoutOverwriting)
        try JSONEncoder().encode(result).write(
            to: request.directory.appendingPathComponent("result.json"), options: .withoutOverwriting)
    }

    private func checkpoints() async throws {
        switch request.kind {
        case .primary, .delayed200, .delayed1000:
            try await waitForText()
            check(!playback.inspect().blank, "First screen was blank")
            let opened = try await clock.present()
            trace.intervals["open"] = .init(begin: launch, end: opened, initial: playback.offset, expected: 1)
            result.values["cold"] = (opened - launch) * 1000
            result.values["openingPieces"] = Double(playback.mountedPieces)
            if scenario.motion {
                if request.kind == .delayed200 { try await Task.sleep(for: .milliseconds(200)) }
                if request.kind == .delayed1000 { try await Task.sleep(for: .seconds(1)) }
                try await firstWheel(opened)
            }
            if request.kind == .primary {
                if scenario.streaming {
                    try await stream()
                    try await control()
                } else if scenario == .tools {
                    try await tools()
                } else if scenario.motion {
                    try await gestures()
                } else if scenario == .short {
                    try await typeSample()
                } else if scenario == .longLine {
                    try await wrapCode()
                }
                try await Task.sleep(for: .seconds(2))
                result.values["settledMiB"] = Double(MemoryReading.current().footprintBytes) / 1_048_576
                result.values["settledMounted"] = Double(playback.mounted)
            }
        case .reopen, .retention: try await reopening()
        case .verify:
            try await waitForText()
            try await verify()
        }
    }

    private func reopening() async throws {
        try await Task.sleep(for: .seconds(2))
        result.values["emptyMiB"] = Double(MemoryReading.current().footprintBytes) / 1_048_576
        let retention = request.kind == .retention
        for iteration in 1...(retention ? 10 : 1) {
            let start = CACurrentMediaTime()
            playback.select(true)
            try await waitForText()
            let ready = try await clock.present()
            result.values["select\(iteration)"] = (ready - start) * 1000
            if retention {
                for n in 0...20 {
                    _ = await clock.refresh()
                    playback.move(to: abs(Double(n - 10) / 10) * playback.range)
                }
            }
            playback.jumpToMiddle()
            _ = try await clock.present()
            let before = playback.readingPoint
            let y = playback.offset
            let line = visibleCodeLine()
            result.values["selectedLine\(iteration)"] = line.map(Double.init)
            playback.select(false)
            _ = try await clock.present()
            let warm = CACurrentMediaTime()
            playback.select(true)
            try await waitForTextIfNeeded()
            let after = try await clock.present()
            result.values["warm\(iteration)"] = (after - warm) * 1000
            try await Task.sleep(for: .milliseconds(400))
            let returned = playback.readingPoint
            let restored = visibleCodeLine()
            result.values["returnedLine\(iteration)"] = restored.map(Double.init)
            check(returned?.index == before?.index, "Return changed the visible entry")
            if let before, let returned {
                let drift = abs(returned.offset - before.offset)
                result.values["anchorDrift\(iteration)"] = drift
                check(drift <= 1, "Return changed the reading position")
            }
            if let line { check(line == restored, "Return changed the visible code line") }
            result.values["returnDrift\(iteration)"] = abs(playback.offset - y)
            // Each cycle opens at the end. Clear the saved mid-thread anchor
            // only after testing whether the client restored it correctly.
            if retention { playback.latest() }
            playback.closeThread()
            try await Task.sleep(for: .seconds(5))
            result.values["retained\(iteration)MiB"] = Double(MemoryReading.current().footprintBytes) / 1_048_576
        }
        if let first = result.values["retained1MiB"], let last = result.values["retained10MiB"] {
            result.values["growthMiB"] = last - first
        }
    }

    private func visibleCodeLine() -> Int? {
        guard scenario == .code, let view = playback.code else { return nil }
        let hit = view.characterIndexForInsertion(at: CGPoint(x: 20, y: playback.visibleRect(of: view).midY))
        guard hit != NSNotFound, hit < (view.string as NSString).length else { return nil }
        return (view.string as NSString).substring(to: hit).utf8.filter { $0 == 10 }.count + 1
    }

    private func waitForTextIfNeeded() async throws {
        if input.turns.count == 1 && !playback.lastReplyReady { try await waitForText() }
    }

    private func typeSample() async throws {
        let sample = "Review this section"
        try await measure("type") {
            playback.editor.insertText(sample, replacementRange: playback.editor.selectedRange())
        }
        check(playback.editor.string == sample, "Composer edit was lost")
    }

    func wrapCode() async throws {
        try await measure("wrap") { check(playback.toggleWrap(), "Missing Wrap button") }
        try await measure("unwrap") { check(playback.toggleWrap(), "Wrap did not reset") }
    }

    private func tools() async throws {
        for action in TranscriptPlayback.Action.allCases {
            try await measure(action.rawValue) {
                check(playback.perform(action), "Incorrect state after \(action.rawValue)")
            }
            try await Task.sleep(for: .milliseconds(180))
        }
    }
}
