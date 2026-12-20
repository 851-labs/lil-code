import AppKit
import LilCodeClient
import LilCodeUI
import UniformTypeIdentifiers

extension ComponentStory {
    static let benchmarks = ComponentStory(
        "benchmarks", "Benchmarks", "gauge.with.dots.needle.67percent",
        "Each refresh at 120 Hz takes 8.33 ms. Aim for 119 estimated FPS with 99% of gaps under 10 ms. Times are in ms and memory is in MiB.",
        keywords: ["transcript", "scrub", "FPS", "120 Hz", "memory", "resize", "latency", "baseline"]
    ) { _ in
        let page = BenchmarksPage()
        let example = ComponentExample(page, widths: 400...ComponentExample.columnWidth) { width, _ in
            page.height(width)
        }
        page.resize = { [weak example] in example?.needsMeasurement() }
        example.stop = { [weak page] in page?.cancel() }
        return example
    }
}

@MainActor final class BenchmarksPage: Surface {
    let table = ReadingTable()
    private let modes = NSPopUpButton()
    private let action = NSButton()
    private let replay = NSButton()
    private let compare = NSButton()
    private let saved = NSPopUpButton()
    private let pin = NSButton()
    private let folder = NSButton()
    private let expand = NSButton()
    private var expanded = false
    private let metric = NSPopUpButton()
    private let progress = Chrome.label("", 12, color: .secondaryLabelColor)
    private let selection = Chrome.label("", 14, weight: .semibold)
    private let detail = Chrome.paragraph("", size: 12)
    private let trend = Chrome.label("", 12, color: .secondaryLabelColor)
    private let machine = Chrome.label("", 12, color: .secondaryLabelColor)
    private let separator = Chrome.separator()
    private var history = [ReadingArchive]()
    private var run: ReadingArchive?
    private var task: Task<Void, Never>?
    private let root: URL
    var resize: () -> Void = {}
    private var mode: ReadingMode { ReadingMode.allCases[max(0, modes.indexOfSelectedItem)] }
    private var pinKey: String { "Pixelbook.transcript." + mode.rawValue }
    private var pinned: String? { UserDefaults.standard.string(forKey: pinKey) }

    init(root: URL = ReadingArchive.root) {
        self.root = root
        super.init()
        add(
            modes, action, replay, compare, saved, pin, folder, expand, progress, table, selection, detail, metric,
            trend,
            machine, separator)
        modes.addItems(withTitles: ["Quick", "Baseline", "Memory", "Visual checks", "Limits"])
        for (popup, label, selector) in [
            (modes, "Run type", #selector(chooseMode)), (saved, "Past runs", #selector(chooseRun)),
            (metric, "History metric", #selector(describe)),
        ] {
            popup.target = self
            popup.action = selector
            popup.setAccessibilityLabel(label)
        }
        for (button, title, selector) in [
            (action, "Run", #selector(start)), (replay, "Replay row", #selector(repeatSelection)),
            (compare, "Compare…", #selector(compareBuilds)), (pin, "Pin", #selector(pinRun)),
            (folder, "Show files", #selector(showFiles)),
            (expand, "More details", #selector(expandDetails)),
        ] {
            button.title = title
            button.bezelStyle = .rounded
            button.setButtonType(.momentaryPushIn)
            button.target = self
            button.action = selector
        }
        action.bezelColor = .controlAccentColor
        expand.bezelStyle = .inline
        expand.controlSize = .small
        replay.toolTip = "Run the selected case in a new process."
        compare.toolTip = "Alternate this build with another trusted local copy of Pixelbook."
        pin.toolTip = "Use this run as the reference for this run type."
        table.select = { [weak self] in self?.selectCase() }
        table.replay = { [weak self] in self?.repeatSelection() }
        reload(prefer: UserDefaults.standard.string(forKey: "Pixelbook.transcript.baseline"))
    }
    required init?(coder: NSCoder) { nil }

    private func reload(prefer: String? = nil) {
        history = ReadingArchive.recent(in: root)
        saved.removeAllItems()
        for item in history {
            let stamp = item.date.formatted(date: .abbreviated, time: .shortened)
            let build = String(item.builds[0].version.prefix(10))
            let name =
                "\(item.mode.rawValue.capitalized) · \(stamp) · \(build)" + (item.complete ? "" : " · Partial")
            saved.menu?.addItem(withTitle: name, action: nil, keyEquivalent: "")
        }
        if history.isEmpty {
            saved.addItem(withTitle: "No runs saved yet")
            chooseMode()
        } else {
            saved.selectItem(at: history.firstIndex { $0.id == prefer } ?? 0)
            chooseRun()
        }
        enabled()
    }

    @objc private func chooseMode() {
        run = history.first { $0.mode == mode }
        let index = history.firstIndex { $0.id == run?.id }
        saved.selectItem(at: index ?? (history.isEmpty ? 0 : -1))
        if index == nil && !history.isEmpty {
            if saved.numberOfItems == history.count { saved.addItem(withTitle: "No runs in this mode") }
            saved.selectItem(at: history.count)
            saved.lastItem?.isEnabled = false
        }
        displayRun()
    }

    @objc private func chooseRun() {
        guard history.indices.contains(saved.indexOfSelectedItem) else { return }
        let item = history[saved.indexOfSelectedItem]
        run = item
        modes.selectItem(at: ReadingMode.allCases.firstIndex(of: item.mode) ?? 0)
        displayRun()
    }

    private func displayRun() {
        table.load(run, mode: mode)
        metric.removeAllItems()
        for (title, key) in metricChoices {
            metric.addItem(withTitle: title)
            metric.lastItem?.representedObject = key
        }
        if let run {
            let env = run.environment
            machine.stringValue =
                "\(env.hardware) · \(env.hz) Hz · \(env.debug ? "Debug":"Release") · \(env.system)"
        } else {
            machine.stringValue = "Use Release for timing. The test window ignores clicks and uses synthetic data."
        }
        progress.stringValue =
            switch mode {
            case .quick: "Fast check of five cases. Times in ms, scrub in estimated FPS, memory in MiB."
            case .baseline: "Fresh windows, scroll, resize and reopen. Select a case for details."
            case .memory: "Physical memory in MiB for ten open and close cycles."
            case .verify: "Inspect saved viewport images, selection, links and content outside timed runs."
            case .limits: "Large inputs and a ten-minute stream. Run these separately from everyday cases."
            }
        if let run, run.complete {
            let failed = run.records.filter { !$0.result.failures.isEmpty }.count
            let invalid = run.records.filter { !$0.result.invalid.isEmpty }.count
            let motion = table.rows.filter { run.metric("scrubFPS", for: $0) != nil }
            let pace = motion.filter {
                (run.metric("scrubFPS", for: $0) ?? 0) >= 119
                    && (run.metric("scrubGapP99", for: $0) ?? .infinity) < 10
            }
            var counts = [String]()
            if !motion.isEmpty && run.mode != .quick && run.environment.hz >= 120 {
                counts.append("\(pace.count) of \(motion.count) meet scrub pace")
            }
            let stream: ReadingCase = run.mode == .limits ? .soak : .live
            if let live = run.metric("updateP95", for: stream), let edits = run.metric("typingP95", for: stream) {
                counts.append(String(format: "p95 updates %.0f ms, typing %.0f ms", live, edits))
            }
            if failed > 0 { counts.append("\(failed) of \(run.records.count) visits failed") }
            if invalid > 0 { counts.append("\(invalid) invalid") }
            if !counts.isEmpty {
                progress.stringValue = counts.joined(separator: "   ·   ")
            }
        }
        progress.toolTip = progress.stringValue
        enabled()
        selectCase()
    }

    private var metricChoices: [(String, String)] {
        switch mode {
        case .memory: [("Growth · MiB", "growthMiB"), ("Peak · MiB", "peakMiB")]
        case .verify: [("Images", "snapshots")]
        default:
            [
                ("Scrub · FPS", "scrubFPS"), ("Open · ms", "cold"), ("First scroll · ms", "firstGapMax"),
                ("Reading · FPS", "readingFPS"), ("Fast wheel · FPS", "fastFPS"),
                ("Scrub p99 · ms", "scrubGapP99"), ("Jump · ms", "jumpMiddle"),
                ("Resize p95 · ms", "resizeLatencyP95"), ("Settled · MiB", "settledMiB"),
                ("Stream p95 · ms", "updateP95"), ("Typing p95 · ms", "typingP95"),
                ("Signal p95 · ms", "controlSignalP95"),
            ]
        }
    }

    private func selectCase() {
        expanded = false
        if let run, let key = table.selected, table.kind == .primary,
            let item = metric.selectedItem?.representedObject as? String, run.metric(item, for: key) == nil
        {
            let preferred = key.streaming ? "updateP95" : key.motion ? "scrubFPS" : "cold"
            if let index = metricChoices.firstIndex(where: { $0.1 == preferred }) {
                metric.selectItem(at: index)
            }
        }
        describe()
    }

    @objc private func expandDetails() {
        expanded.toggle()
        describe()
    }

    @objc private func describe() {
        guard let key = table.selected else { return }
        selection.stringValue = key.title
        detail.stringValue = key.note
        expand.isHidden = true
        trend.stringValue = "Run this case to begin its history."
        if let run {
            let info = ReadingDetails(scenario: key, kind: table.kind, run: run, history: history, pinned: pinned)
            expand.isHidden = !key.motion || table.kind != .primary || info.rows.isEmpty
            expand.title = expanded ? "Less detail" : "More details"
            detail.stringValue = expanded ? info.summary : info.overview
            if let item = metric.selectedItem?.representedObject as? String {
                trend.stringValue = info.timeline(item)
            }
        }
        trend.toolTip = trend.stringValue
        needsLayout = true
        resize()
    }

    private func enabled() {
        let idle = task == nil
        modes.isEnabled = idle
        saved.isEnabled = idle && !history.isEmpty
        compare.isEnabled = idle
        replay.isEnabled = idle
        folder.isEnabled = run != nil
        pin.isEnabled = idle && run?.complete == true
        pin.title = pinned != nil && run?.id == pinned ? "Unpin" : "Pin"
        action.title = idle ? "Run" : "Stop"
    }

    @objc private func pinRun() {
        guard let run else { return }
        UserDefaults.standard.set(pinned == run.id ? nil : run.id, forKey: pinKey)
        enabled()
        describe()
    }

    @objc private func showFiles() {
        if let run { NSWorkspace.shared.open(root.appendingPathComponent(run.id, isDirectory: true)) }
    }

    func cancel() { task?.cancel() }

    @objc private func start() {
        if task != nil {
            cancel()
            return
        }
        performSuite(ReadingOptions(mode: mode, root: root))
    }

    @objc private func repeatSelection() {
        guard let key = table.selected, task == nil else { return }
        performSuite(ReadingOptions(mode: mode, scenario: key, root: root))
    }

    @objc private func compareBuilds() {
        guard let window else { return }
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.applicationBundle]
        panel.message = "Select a trusted Pixelbook.app. Each build will run five times in alternating order."
        panel.prompt = "Compare"
        panel.beginSheetModal(for: window) { [weak self] response in
            guard response == .OK, let self, let file = panel.url else { return }
            performSuite(ReadingOptions(mode: mode, rounds: 5, root: root, against: file))
        }
    }

    private func performSuite(_ options: ReadingOptions) {
        guard task == nil else { return }
        task = Task { [weak self] in
            guard let self else { return }
            defer {
                task = nil
                enabled()
            }
            do {
                let archive = try await ReadingSuite.run(options) { [weak self] text in
                    self?.progress.stringValue = text
                }
                reload(prefer: archive.id)
            } catch {
                reload()
                progress.stringValue =
                    error is CancellationError
                    ? "Stopped. Completed visits are saved." : error.localizedDescription
            }
        }
        enabled()
    }

    func height(_ width: CGFloat) -> CGFloat {
        detail.preferredMaxLayoutWidth = width
        return table.height + 224 + ceil(detail.fittingSize.height)
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        guard w >= 390 else { return }
        let modeWidth = min(152, w - 272)
        modes.place(0, 0, modeWidth, 28)
        action.place(modeWidth + 6, 0, 66, 28)
        replay.place(modeWidth + 77, 0, 98, 28)
        compare.place(w - 94, 0, 94, 28)
        progress.place(2, 35, w - 4, 19)
        table.place(0, 64, w, table.height)
        let y = table.frame.maxY + 18
        selection.place(2, y, w - 110, 20)
        expand.place(w - 100, y, 100, 20)
        let bottom = y + 24 + Chrome.placeParagraph(detail, at: y + 24, width: w)
        metric.place(0, bottom + 9, 148, 26)
        trend.place(158, bottom + 12, w - 162, 20)
        separator.place(0, bottom + 49, w, 1)
        saved.place(0, bottom + 62, w - 173, 28)
        pin.place(w - 167, bottom + 62, 67, 28)
        folder.place(w - 96, bottom + 62, 96, 28)
        machine.place(2, bottom + 96, w - 4, 18)
    }
}
