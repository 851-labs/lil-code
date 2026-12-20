import Foundation

extension ReadingCase {
    var note: String {
        switch self {
        case .short: "Check a short conversation, type in the composer and open the thread again."
        case .chat: "Read 180 replies with short code samples and formatted text."
        case .history: "Scrub 5,000 turns with a small code block in every fifth reply."
        case .mixed: "Open one answer with 467 alternating prose and code sections."
        case .prose: "Use the same byte count as the mixed answer with no code blocks."
        case .code: "Scroll immediately as the 10,000-line Swift block receives its colors."
        case .markdown: "Reflow 132 sections with links, quotes, tasks, emoji and multilingual code."
        case .blocks: "Check headings, tables, lists, references, diagrams and seven kinds of fence."
        case .tools: "Open work, nine searches and delayed image strips. Review an approval and a failed run."
        case .live, .cancel, .soak:
            "Send 20 updates and eight composer edits per second. Read away from the end, then catch up."
        case .massive: "Traverse 50,000 pairs of prompts and replies."
        case .paragraph: "Reflow one very long paragraph with no Markdown breaks."
        case .fences: "Scroll a single answer containing 640 small Swift blocks."
        case .unicode: "Check Unicode selection, wrapping and horizontal scrolling with 4,000 lines."
        case .longLine: "Toggle wrapping on a 64 KiB line of code."
        }
    }
}

struct ReadingDetails {
    let scenario: ReadingCase
    let kind: VisitKind
    let run: ReadingArchive
    let history: [ReadingArchive]
    let pinned: String?

    var rows: [ReadingRecord] { run.samples(scenario, kind: kind) }

    var summary: String { describe(expanded: true) }
    var overview: String { describe(expanded: !scenario.motion || kind != .primary) }

    private func describe(expanded: Bool) -> String {
        guard !rows.isEmpty else { return scenario.note }
        var parts = [String]()
        func add(_ key: String, _ label: String, _ unit: String = " ms", visit: VisitKind? = nil) {
            guard expanded || ["readingFPS", "fastFPS", "scrubGapP99"].contains(key) else { return }
            guard let value = run.metric(key, for: scenario, kind: visit ?? kind) else { return }
            parts.append(label + " " + String(format: "%.1f", value) + unit)
        }
        if kind == .primary {
            add("firstGapMax", "At +200 ms", visit: .delayed200)
            add("firstGapMax", "At +1 s", visit: .delayed1000)
            add("wheelFPS", "Wheel from end", " fps")
            if expanded, let distance = run.metric("wheelTravel", for: scenario),
                let target = run.metric("wheelRequested", for: scenario), distance < target * 0.85
            {
                parts.append(String(format: "Moved %.0f of %.0f pt from the end", distance, target))
            }
            add("readingFPS", "Reading", " fps")
            add("fastFPS", "Fast", " fps")
            add("scrubGapP99", "Scrub p99")
            let values = rows.filter { $0.result.invalid.isEmpty }.map(\.result.values)
            func total(_ key: String) -> Int { Int(values.reduce(0) { $0 + ($1[key] ?? 0) }) }
            if total("scrubSent") > 0 {
                parts.append(
                    "\(total("scrubBlank")) blank, \(total("scrubWrong")) wrong in \(total("scrubSent")) checks")
                if expanded && total("scrubMissing") > 0 {
                    parts.append("\(total("scrubMissing")) missing signals")
                }
                if !values.contains(where: { ($0["scrubGapCount"] ?? 0) >= 1000 }) {
                    parts.append("Too few gaps per visit for a p99")
                }
            }
            if let worst = rows.filter({ $0.result.invalid.isEmpty }).max(by: {
                ($0.result.values["scrubGapMax"] ?? 0) < ($1.result.values["scrubGapMax"] ?? 0)
            })?.result.values, let gap = worst["scrubGapMax"], let at = worst["scrubWorstAt"] {
                parts.append(String(format: "Worst gap %.1f ms at %.2f s", gap, at / 1000))
            }
            add("resizeWorkP95", "Resize work p95")
            if expanded && total("resizeSent") > 0 {
                parts.append("\(total("resizeSkipped")) resize requests skipped")
                if run.metric("resizeLatencyP95", for: scenario) == nil,
                    let worst = values.compactMap({ $0["resizeLatencyMax"] }).max()
                {
                    parts.append(String(format: "Under 100 changes per visit, worst %.1f ms", worst))
                }
            }
            add("jumpMiddle", "Jump")
            add("select1", "Select", visit: .reopen)
            add("warm1", "Return", visit: .reopen)
            if let before = run.metric("selectedLine1", for: scenario, kind: .reopen),
                let after = run.metric("returnedLine1", for: scenario, kind: .reopen)
            {
                parts.append("Line \(Int(before)) → \(Int(after)) on return")
            }
            add("updateP95", "Stream p95")
            add("typingP95", "Typing p95")
            add("controlSignalP95", "Stationary signal p95")
            add("controlSteadyFPS", "Stationary cadence", " fps")
            if total("edits") > 0 { parts.append("\(total("edits")) edits, \(total("packets")) updates") }
            add("catchUpMax", "Catch up")
            add("maxDrift", "Drift", " pt")
            add("work", "Open work")
            add("type", "Edit")
            add("images48", "Images")
            add("wrap", "Wrap")
            add("peakMiB", "Peak", " MiB")
        } else if kind == .verify {
            add("checkedReplies", "Checked replies", "")
            add("accessibleTextViews", "Accessible text views", "")
            if let note = rows.flatMap(\.result.warnings).first { parts.append(note) }
        } else if kind == .retention {
            add("emptyMiB", "Empty window", " MiB")
            add("growthMiB", "Growth after ten cycles", " MiB")
        }
        let visits = run.records.filter { $0.result.scenario == scenario }
        var issues = [String]()
        var seen = Set<String>()
        for visit in visits {
            for reason in visit.result.failures + visit.result.invalid {
                guard seen.insert("\(visit.build)-\(visit.result.kind)-\(reason)").inserted else { continue }
                let group = visits.filter { $0.build == visit.build && $0.result.kind == visit.result.kind }
                let count = group.filter {
                    $0.result.failures.contains(reason) || $0.result.invalid.contains(reason)
                }.count
                let label = visit.build == 0 ? "" : "Other build · "
                let sample = group.count > 1 ? " (\(count)/\(group.count))" : ""
                issues.append(label + reason + sample)
            }
        }
        let lines = [issues, parts].filter { !$0.isEmpty }.map { $0.joined(separator: "   ·   ") }
        return lines.isEmpty ? scenario.note : lines.joined(separator: "\n")
    }

    func timeline(_ metric: String) -> String {
        func number(_ value: Double) -> String { String(format: "%.1f", value) }
        let available = history.filter {
            $0.complete && $0.date <= run.date && run.compatible(with: $0, scenario, kind: kind)
        }
        guard let current = run.metric(metric, for: scenario, kind: kind) else {
            return "No comparable samples for this metric."
        }
        var parts = [String]()
        let samples = available.compactMap { $0.metric(metric, for: scenario, kind: kind) }.prefix(5)
        if samples.count > 1 { parts.append(samples.reversed().map(number).joined(separator: " → ")) }
        if let reference = available.first(where: { $0.id == pinned && $0.id != run.id }),
            let before = reference.metric(metric, for: scenario, kind: kind), before > 0
        {
            parts.append(String(format: "%+.1f%% vs pinned", 100 * (current / before - 1)))
        }
        if run.builds.count == 2 && !run.canPair(scenario) {
            parts.append("Cannot verify matching tool examples")
        } else if let other = run.metric(metric, for: scenario, kind: kind, build: 1) {
            parts.append("Other build " + number(other))
            if let comparison = run.comparison(metric, for: scenario, history: history) {
                let verdict =
                    comparison.confirmed ? "Regression" : comparison.flagged ? "Recheck" : "Within tolerance"
                parts.append("\(verdict) · \(comparison.worse) of \(comparison.pairs) slower")
            }
        }
        let values = rows.compactMap { $0.result.invalid.isEmpty ? $0.result.values[metric] : nil }
        if let worst = metric.hasSuffix("FPS") ? values.min() : values.max() {
            let visits = values.count == 1 ? "1 visit" : "\(values.count) visits"
            parts.append(visits + " · worst " + number(worst))
        }
        return parts.joined(separator: "   ·   ")
    }
}
