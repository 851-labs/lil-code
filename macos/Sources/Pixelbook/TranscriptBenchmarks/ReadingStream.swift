import AppKit
import QuartzCore

extension ReadingVisit {
    /// Packet sequence numbers are part of the synthetic prose and code comments.
    /// Decode them from the final visible text view, independently of the producer.
    private var displayedRevision: Int? {
        guard let tail = playback.visibleTail, let marker = tail.lastIndex(of: "v") else { return nil }
        return Int(tail[tail.index(after: marker)...].prefix(5))
    }

    func stream() async throws {
        playback.beginReply()
        try await Task.sleep(for: .milliseconds(150))
        let start = CACurrentMediaTime()
        let count = scenario.streamSeconds * 20
        let edits = scenario.streamSeconds * 8
        var expected = ""
        var scheduled = [ReadingEvent]()
        var visible = [Int: Int]()
        var sent = 0
        var typed = 0
        var shown = 0
        var reading: Double?
        var jump: Double?
        var drift = 0.0
        var merged = 0
        let alphabet = Array("Check the sidebar and keep typing. ")
        while true {
            let now = await clock.refresh()
            let elapsed = now - start
            if elapsed >= 10 && reading == nil {
                playback.move(to: playback.offset - 2 * playback.scroll.contentSize.height)
                reading = playback.offset
                check(!playback.following, "Unable to leave the live tail")
            }
            if elapsed >= 20 && jump == nil {
                jump = CACurrentMediaTime()
                playback.latest()
            }
            if let reading, jump == nil { drift = max(drift, abs(playback.offset - reading)) }
            while sent < count && Double(sent) / 20 <= elapsed {
                let due = start + Double(sent) / 20
                let name = due < start + 10 || due >= start + 20 ? "update" : "away"
                scheduled.append(
                    ReadingEvent(name: name, index: sent + 1, due: due, sent: CACurrentMediaTime(), frame: nil))
                playback.append(input.chunk(sent))
                sent += 1
            }
            var editsThisFrame = [ReadingEvent]()
            while typed < edits && Double(typed) / 8 <= elapsed {
                let due = start + Double(typed) / 8
                let character = String(alphabet[typed % alphabet.count])
                editsThisFrame.append(
                    ReadingEvent(
                        name: "typing", index: typed + 1, due: due, sent: CACurrentMediaTime(), frame: nil))
                playback.editor.insertText(character, replacementRange: playback.editor.selectedRange())
                expected += character
                typed += 1
                if playback.editor.string != expected && result.values["firstDivergence"] == nil {
                    result.values["firstDivergence"] = Double(typed)
                }
            }
            let revision = displayedRevision ?? 0
            guard revision <= sent else {
                check(false, "The visible packet number was ahead of the producer")
                break
            }
            if revision > shown || !editsThisFrame.isEmpty {
                let frame = try clock.mark()
                if revision > shown {
                    if let jump, result.values["jumpRevision"] == nil {
                        result.values["jumpRevision"] = Double(revision)
                        trace.events.append(
                            ReadingEvent(name: "catchUp", index: revision, due: jump, sent: jump, frame: frame))
                    }
                    var batch = 0
                    for i in (shown + 1)...revision where scheduled[i - 1].name == "update" {
                        visible[i] = frame
                        batch += 1
                    }
                    merged += max(0, batch - 1)
                    shown = revision
                }
                for edit in editsThisFrame {
                    trace.events.append(
                        ReadingEvent(
                            name: edit.name, index: edit.index, due: edit.due, sent: edit.sent, frame: frame))
                }
            }
            if sent == count && typed == edits && (shown == count || scenario == .cancel)
                && elapsed >= Double(scenario.streamSeconds)
            {
                break
            }
            if elapsed > Double(scenario.streamSeconds) + 5 { break }
        }
        result.values["beforeFinishEdits"] = Double(playback.editor.string.utf16.count)
        result.values["finishAfter"] = (CACurrentMediaTime() - start) * 1000
        playback.finish(cancel: scenario == .cancel)
        if scenario == .cancel {
            // The last update might still be in flight when Stop was pressed.
            // Give it a presentation timestamp only after observing the text.
            let limit = CACurrentMediaTime() + 1
            while shown < count && CACurrentMediaTime() < limit {
                _ = await clock.refresh()
                if displayedRevision == count {
                    let final = try clock.mark()
                    for index in (shown + 1)...count { visible[index] = final }
                    merged += count - shown - 1
                    shown = count
                }
            }
        }
        try await Task.sleep(for: .milliseconds(450))
        for item in scheduled {
            trace.events.append(
                ReadingEvent(
                    name: item.name, index: item.index, due: item.due, sent: item.sent, frame: visible[item.index])
            )
        }
        var byFrame = [Int: Double]()
        for name in ["typing", "update", "catchUp"] {
            let group = trace.events.filter { $0.name == name }
            var times = [Double]()
            for event in group {
                guard let frame = event.frame, let time = clock.time(frame) else { continue }
                times.append((time - event.due) * 1000)
                byFrame[frame] = time
            }
            result.record(name, times)
            result.record(name + "Queue", group.map { ($0.sent - $0.due) * 1000 })
            result.values[name + "Missing"] = Double(group.count - times.count)
            if group.count != times.count {
                result.warnings.append("\(name) missing \(group.count-times.count) receipts")
            }
        }
        trace.presentations = byFrame
        result.values["maxDrift"] = drift
        result.values["merged"] = Double(merged)
        result.values["packets"] = Double(sent)
        result.values["edits"] = Double(typed)
        result.values["finalEdits"] = Double(playback.editor.string.utf16.count)
        check(shown == count && playback.following, "Last revision was not visible")
        if scenario == .cancel {
            check(displayedRevision == count, "Cancellation changed the visible partial answer")
        }
        check(drift <= 1, "Reading position moved while the reply was streaming")
        check(playback.editor.string == expected && typed == edits, "Composer text diverged")
        check(
            playback.answer.map { Data($0.utf8) == input.stream } == true, "Reply did not match the packet stream")
        check(playback.settled, "Reply did not end")
    }
}
