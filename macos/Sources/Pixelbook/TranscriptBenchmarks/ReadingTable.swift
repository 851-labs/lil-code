import AppKit
import LilCodeUI

struct ReadingColumn {
    let title: String
    let key: String
    let help: String
    let decimals: Int

    init(_ title: String, _ key: String, _ help: String, _ decimals: Int = 1) {
        self.title = title
        self.key = key
        self.help = help
        self.decimals = decimals
    }

    static let name = Self("Conversation", "", "Choose a case to see the worst pause and run history.")
    static let common: [Self] = [
        .name, Self("Open", "cold", "Launch to the first readable screen, in milliseconds.", 0),
        Self("First", "firstGapMax", "Worst gap in the first six wheel steps, in milliseconds."),
        Self("Scrub", "scrubFPS", "Estimated moving frames per second. Goal 119 or higher."),
        Self("Blanks", "scrubBlank", "Total blank samples across the selected build's scrub visits.", 0),
        Self(
            "Resize", "resizeLatencyP95", "95th percentile of resize request to observed frame, in milliseconds."),
        Self("Misses", "scrubMissed", "Estimated missed refreshes while scrubbing.", 0),
        Self("MiB", "settledMiB", "Physical footprint after two idle seconds.", 0),
    ]
    static let retention: [Self] = [
        .name, Self("Empty", "emptyMiB", "Empty conversation, in MiB."),
        Self("First", "retained1MiB", "Retained footprint after the first close, in MiB."),
        Self("Tenth", "retained10MiB", "Retained footprint after the tenth close, in MiB."),
        Self("Growth", "growthMiB", "Change from cycle one to cycle ten, in MiB."),
        Self("Peak", "peakMiB", "Largest sample, in MiB."),
    ]
    static let verify: [Self] = [
        .name, Self("Images", "snapshots", "Viewport snapshots saved outside timed runs.", 0),
        Self("Peak MiB", "peakMiB", "Peak memory including the image checks.", 0),
    ]
    static func columns(for mode: ReadingMode) -> [Self] {
        switch mode {
        case .memory: retention
        case .verify: verify
        default: common
        }
    }
    func formatted(_ value: Double) -> String {
        String(format: "%.*f", decimals, value)
    }
}

@MainActor final class ReadingTable: Surface, NSTableViewDataSource, NSTableViewDelegate {
    let table = NSTableView()
    let scroll = NSScrollView()
    var select: () -> Void = {}
    var replay: () -> Void = {}
    var rows = ReadingCase.standard
    var columns: [ReadingColumn] = []
    var archive: ReadingArchive?
    var kind: VisitKind = .primary
    private var headers = [NSTextField]()
    private let rule = Chrome.separator()
    private var changing = false
    var selected: ReadingCase? { rows.indices.contains(table.selectedRow) ? rows[table.selectedRow] : nil }
    var height: CGFloat { 28 + CGFloat(rows.count) * table.rowHeight }

    init() {
        super.init()
        table.headerView = nil
        table.style = .plain
        table.backgroundColor = .clear
        table.rowHeight = 32
        table.intercellSpacing = .zero
        table.selectionHighlightStyle = .regular
        table.columnAutoresizingStyle = .noColumnAutoresizing
        table.delegate = self
        table.dataSource = self
        table.target = self
        table.doubleAction = #selector(runRow)
        table.setAccessibilityLabel("Transcript measurements")
        scroll.drawsBackground = false
        scroll.documentView = table
        add(rule, scroll)
        load(nil, mode: .quick)
    }
    required init?(coder: NSCoder) { nil }

    func load(_ run: ReadingArchive?, mode: ReadingMode) {
        changing = true
        defer { changing = false }
        let previous = selected
        archive = run
        rows = mode.cases
        if let run {
            for item in run.records where !rows.contains(item.result.scenario) {
                rows.append(item.result.scenario)
            }
        }
        kind = mode == .memory ? .retention : mode == .verify ? .verify : .primary
        columns = ReadingColumn.columns(for: mode)
        for column in table.tableColumns { table.removeTableColumn(column) }
        for label in headers { label.removeFromSuperview() }
        headers = columns.map { info in
            let column = NSTableColumn(identifier: .init(info.title))
            column.title = info.title
            column.minWidth = 0
            column.resizingMask = []
            table.addTableColumn(column)
            let label = Chrome.label(info.title, 12, color: .secondaryLabelColor, weight: .medium)
            label.alignment = info.key.isEmpty ? .left : .right
            label.toolTip = info.help
            addSubview(label)
            return label
        }
        table.reloadData()
        let key =
            previous.flatMap { wanted in
                run?.records.contains(where: { $0.result.scenario == wanted }) == true ? wanted : nil
            } ?? run?.records.first?.result.scenario ?? .chat
        table.selectRowIndexes(IndexSet(integer: rows.firstIndex(of: key) ?? 0), byExtendingSelection: false)
        needsLayout = true
    }

    @objc private func runRow() { if table.clickedRow >= 0 { replay() } }
    func tableViewSelectionDidChange(_ notification: Notification) { if !changing { select() } }
    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard let column = tableColumn, let i = table.tableColumns.firstIndex(of: column),
            columns.indices.contains(i), rows.indices.contains(row)
        else { return nil }
        let key = rows[row]
        let info = columns[i]
        let field = Chrome.label("", 12)
        let visits = archive?.records.filter { $0.result.scenario == key } ?? []
        let failed = visits.contains { !$0.result.failures.isEmpty }
        let invalid = visits.contains { !$0.result.invalid.isEmpty }
        if i == 0 {
            field.stringValue = (failed || invalid ? "⚠︎ " : "") + key.title
            if failed || invalid { field.textColor = .systemRed }
        } else {
            let value = archive?.metric(info.key, for: key, kind: kind)
            field.alignment = .right
            field.font = .monospacedDigitSystemFont(
                ofSize: 12, weight: info.key == "scrubFPS" ? .semibold : .regular)
            if let value {
                field.stringValue = info.formatted(value)
                if info.key == "scrubFPS" {
                    let meetsTarget =
                        value >= 119 && (archive?.metric("scrubGapP99", for: key) ?? .infinity) < 10
                        && (archive?.environment.hz ?? 0) >= 120 && !failed && !invalid
                    field.textColor = meetsTarget ? .systemGreen : .systemOrange
                }
                if info.key == "scrubBlank" {
                    let total = visits.filter { $0.build == 0 && $0.result.invalid.isEmpty }
                        .reduce(0) { $0 + ($1.result.values[info.key] ?? 0) }
                    field.stringValue = info.formatted(total)
                    if total > 0 { field.textColor = .systemRed }
                }
            } else {
                let timedOut = visits.contains { $0.result.failures.contains { $0.contains("Timed out") } }
                field.stringValue =
                    i == 1 && timedOut
                    ? "Timeout" : i == 1 && failed ? "Failed" : i == 1 && invalid ? "Invalid" : "—"
                field.textColor = .secondaryLabelColor
            }
        }
        let cell = NSTableCellView(frame: NSRect(x: 0, y: 0, width: column.width, height: table.rowHeight))
        field.frame = NSRect(x: 4, y: 7, width: max(0, column.width - 8), height: 18)
        field.autoresizingMask = [.width]
        cell.textField = field
        cell.addSubview(field)
        cell.toolTip = info.help
        return cell
    }

    override func layout() {
        super.layout()
        let width = bounds.width
        guard width > 0 else { return }
        let compact = width < 625 && columns.count == 8
        let hidden = compact ? [4, 6, 7] : []
        let remaining = columns.count - 1 - hidden.count
        let first = max(140, width * 0.25)
        let cell = floor((width - first) / CGFloat(remaining))
        scroll.place(0, 28, width, height - 28)
        rule.place(0, 26, width, 1)
        var x: CGFloat = 0
        for i in columns.indices {
            let column = table.tableColumns[i]
            let hide = hidden.contains(i)
            if column.isHidden != hide { column.isHidden = hide }
            headers[i].isHidden = hide
            if hide { continue }
            let w = i == 0 ? width - cell * CGFloat(remaining) : cell
            if column.width != w { column.width = w }
            headers[i].place(x + 4, 2, w - 8, 18)
            x += w
        }
    }
}
