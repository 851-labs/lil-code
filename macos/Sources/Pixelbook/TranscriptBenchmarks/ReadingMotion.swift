import AppKit
import LilCodeClient
import QuartzCore

extension ReadingVisit {
    private func wheel(_ dy: Int) throws {
        guard
            let event = CGEvent(
                scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1,
                wheel1: Int32(-dy), wheel2: 0, wheel3: 0)
        else { throw ReadingError.message("No wheel event") }
        event.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
        event.setIntegerValueField(.scrollWheelEventPointDeltaAxis1, value: Int64(-dy))
        guard let local = NSEvent(cgEvent: event), local.hasPreciseScrollingDeltas else {
            throw ReadingError.message("No precise local wheel event")
        }
        // Deliver only to this window. Never post events to the system.
        playback.scroll.scrollWheel(with: local)
    }

    private func sample(_ start: Double, due: Double, target: Double, resize: Bool = false) throws -> ReadingFrame
    {
        let state = playback.inspect()
        let i = try clock.mark()
        return ReadingFrame(
            index: i, due: due, start: start, submitted: CACurrentMediaTime(), target: target,
            position: resize ? playback.window.frame.width : playback.offset, extent: playback.range,
            column: playback.column, firstEntry: state.first, mounted: playback.mounted, blank: state.blank,
            wrong: state.wrong)
    }

    func firstWheel(_ opened: Double) async throws {
        let initial = playback.offset
        var frames = [ReadingFrame]()
        let begin = CACurrentMediaTime()
        result.values["wheelAfterOpen"] = (begin - opened) * 1000
        var colored: Int?
        for step in 0..<6 {
            if step > 0 { _ = await clock.refresh() }
            let start = CACurrentMediaTime()
            try wheel(-60)
            let frame = try sample(
                start, due: begin + Double(step) / Double(clock.hz), target: initial - Double(step + 1) * 60)
            if scenario == .code && colored == nil && hasCodeColor { colored = frame.index }
            frames.append(frame)
        }
        let end = CACurrentMediaTime()
        var styled: Double?
        if scenario == .code && colored == nil {
            let limit = end + 10
            while !hasCodeColor && CACurrentMediaTime() < limit { _ = await clock.refresh() }
            check(hasCodeColor, "Swift colors did not arrive")
            styled = try await clock.present()
        }
        try await Task.sleep(for: .milliseconds(100))
        if let colored {
            styled = frames.filter { $0.index >= colored }.compactMap { clock.time($0.index) }.first
        }
        if let styled {
            result.values["styledBy"] = (styled - launch) * 1000
        }
        clock.populate(&frames)
        result.motion("first", frames: frames, begin: begin, end: end, initial: initial, hz: clock.hz, expected: 6)
        result.values["firstDistance"] = initial - playback.offset
        check(initial - playback.offset > 0, "First wheel did not move")
        trace.intervals["first"] = .init(begin: begin, end: end, initial: initial, expected: 6)
        trace.phases["first"] = frames
    }

    var hasCodeColor: Bool {
        guard let storage = playback.code?.textStorage, storage.length > 4 else { return false }
        var range = NSRange()
        _ = storage.attribute(.foregroundColor, at: 0, effectiveRange: &range)
        return range.length < min(64, storage.length)
    }

    func gestures() async throws {
        playback.latest()
        try await Task.sleep(for: .milliseconds(150))
        if !request.quick {
            try await drive("wheel", duration: 6, speed: 600)
            try await drive("reading", duration: 6, speed: 600)
            try await drive("fast", duration: 6, speed: 7200)
        }
        try await drive("scrub", duration: request.quick ? 6 : 18)
        if !request.quick {
            try await measure("jumpMiddle") { playback.jumpToMiddle() }
            check(!playback.inspect().blank, "Empty middle after jump")
            try await measure("jumpStart") { playback.move(to: 0) }
            check(playback.offset < 1, "Start unreachable")
            try await measure("jumpLatest") { playback.latest() }
            check(playback.following, "Jump to latest lost the end")
            playback.jumpToMiddle()
            let entry = playback.inspect().first
            let before = playback.offset
            try await drive("resize", duration: 8)
            result.values["resizeDrift"] = abs(playback.offset - before)
            check(entry == playback.inspect().first, "Resize changed the reading entry")
            if scenario == .code || scenario == .unicode || scenario == .blocks { try await wrapCode() }
        }
        try await control()
    }

    func control() async throws {
        try await drive("control", duration: 1)
    }

    /// Advance the gesture by elapsed time. After a stall jump to the current
    /// location rather than playing a burst of overdue scroll events.
    private func drive(_ name: String, duration: Double, speed: Double? = nil) async throws {
        let resize = name == "resize"
        let control = name == "control"
        if !resize && !control { playback.latest() }
        if name == "reading" { playback.move(to: playback.range - 60) }
        try await Task.sleep(for: .milliseconds(120))
        let initial = resize ? playback.window.frame.width : playback.offset
        var frames = [ReadingFrame]()
        let hz = Double(clock.hz)
        let leg = speed.map { min(duration / 2, initial / $0) } ?? duration / 2
        let count = Int(ceil(2 * leg * hz))
        frames.reserveCapacity(count + 1)
        let begin = await clock.refresh()
        var slot = 0
        var previousWheel = 0
        var end = begin
        while slot < count {
            let now = await clock.refresh()
            slot = min(count, max(slot + 1, Int(((now - begin) * hz).rounded())))
            let t = min(Double(slot) / hz, 2 * leg)
            let start = CACurrentMediaTime()
            var target = initial
            if let speed {
                let distance = Int((min(t, 2 * leg - t) * speed).rounded())
                let delta = previousWheel - distance
                previousWheel = distance
                target = max(0, initial - Double(distance))
                if delta != 0 { try wheel(delta) }
            } else if name == "scrub" {
                let fraction = abs(t.truncatingRemainder(dividingBy: 6) - 3) / 3
                target = playback.range * fraction
                playback.move(to: target)
            } else if resize {
                let fraction = abs(t.truncatingRemainder(dividingBy: 4) - 2) / 2
                target = (800 + 380 * fraction).rounded()
                let window = playback.window
                var frame = window.frame
                frame.size.width = target
                window.setFrame(frame, display: false, animate: false)
                window.layoutIfNeeded()
            }
            frames.append(try sample(start, due: begin + t, target: target, resize: resize))
            end = CACurrentMediaTime()
        }
        try await Task.sleep(for: .milliseconds(100))
        clock.populate(&frames, resize: resize)
        if let speed {
            let requested = leg * speed
            let startDistance = (frames.first?.extent ?? initial) - initial
            let travel = frames.map { $0.extent - $0.position }.max() ?? startDistance
            result.values[name + "Travel"] = travel - startDistance
            result.values[name + "Requested"] = requested
            if travel - startDistance < requested * 0.85 {
                result.warnings.append("\(name) covered under 85% of requested distance")
            }
        }
        result.motion(
            name, frames: frames, begin: begin, end: end, initial: initial, hz: clock.hz, expected: count,
            control: control)
        if name == "scrub" {
            let minRatio = frames.map { $0.position / max(1, $0.extent) }.min() ?? 1
            result.values["scrubTopRatio"] = minRatio
            check(minRatio < 0.05 && playback.following, "Scrub did not cover the conversation")
        }
        if resize {
            result.values["narrow"] = frames.map(\.column).min()
            check((result.values["narrow"] ?? 736) < 500 && playback.column == 736, "Reading width did not change")
        }
        trace.intervals[name] = .init(begin: begin, end: end, initial: initial, expected: count)
        trace.phases[name] = frames
    }
}
