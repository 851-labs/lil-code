import AppKit
import LilCodeClient
import LilCodeUI

extension ComponentStory {
    static let colors = ComponentStory(
        "colors", "Colors", "paintpalette",
        "Click a row to copy its current sRGB value. Translucent colors include the alpha channel.",
        keywords: ["NSColor", "appearance", "hex", "table"]
    ) { _ in
        let table = SystemColorTable()
        let example = ComponentExample(table, widths: 280...760) { [weak table] _, _ in table?.height ?? 0 }
        table.copied = { [weak example] in example?.didChange("Copied " + $0) }
        return example
    }
}

final class SystemColorTable: Surface, NSTableViewDataSource, NSTableViewDelegate {
    struct Entry {
        let name: String
        let token: String
        let color: NSColor

        init(_ name: String, _ token: String, _ color: NSColor) {
            self.name = name
            self.token = token
            self.color = color
        }
    }

    let entries: [Entry] = [
        .init("Window", "windowBackgroundColor", .windowBackgroundColor),
        .init("Control", "controlBackgroundColor", .controlBackgroundColor),
        .init("Text field", "textBackgroundColor", .textBackgroundColor),
        .init("Selection", "selectedContentBackgroundColor", .selectedContentBackgroundColor),
        .init("Fill", "systemFill", .systemFill),
        .init("Primary", "labelColor", .labelColor),
        .init("Secondary", "secondaryLabelColor", .secondaryLabelColor),
        .init("Tertiary", "tertiaryLabelColor", .tertiaryLabelColor),
        .init("Separator", "separatorColor", .separatorColor),
        .init("Accent", "controlAccentColor", .controlAccentColor),
        .init("Orange", "systemOrange", .systemOrange),
        .init("Green", "systemGreen", .systemGreen),
        .init("Red", "systemRed", .systemRed),
    ]

    let table = NSTableView()
    var copied: (String) -> Void = { _ in }
    private let titles = ["Color", "NSColor", "sRGB"].map {
        Chrome.label($0, 12, color: .secondaryLabelColor, weight: .medium)
    }
    private let rule = Chrome.separator()
    private let headingHeight: CGFloat = 28
    var height: CGFloat { headingHeight + CGFloat(entries.count) * table.rowHeight }

    init() {
        super.init()
        table.style = .plain
        table.backgroundColor = .clear
        table.rowHeight = 39
        table.intercellSpacing = .zero
        table.headerView = nil
        table.gridStyleMask = [.solidHorizontalGridLineMask]
        table.gridColor = .separatorColor
        table.columnAutoresizingStyle = .noColumnAutoresizing
        table.setAccessibilityLabel("System colors")
        for title in titles {
            let column = NSTableColumn(identifier: .init(title.stringValue))
            column.title = title.stringValue
            column.minWidth = 0
            column.resizingMask = []
            table.addTableColumn(column)
            addSubview(title)
        }
        titles.last?.alignment = .right
        table.delegate = self
        table.dataSource = self
        table.target = self
        table.action = #selector(copyRow)
        table.doubleAction = #selector(copyRow)
        add(table, rule)
        NotificationCenter.default.addObserver(
            self, selector: #selector(refresh), name: NSColor.systemColorsDidChangeNotification, object: nil)
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        refresh()
    }

    @objc private func refresh() { table.reloadData() }

    func hex(_ index: Int) -> String? {
        guard entries.indices.contains(index) else { return nil }
        var result: String?
        effectiveAppearance.performAsCurrentDrawingAppearance {
            guard let value = entries[index].color.usingColorSpace(.sRGB) else { return }
            var channels = [value.redComponent, value.greenComponent, value.blueComponent]
            if value.alphaComponent < 1 { channels.append(value.alphaComponent) }
            result = "#" + channels.map { String(format: "%02X", Int(($0 * 255).rounded())) }.joined()
        }
        return result
    }

    func copy(_ row: Int, to board: NSPasteboard) {
        guard let value = hex(row) else { return }
        board.clearContents()
        if board.setString(value, forType: .string) { copied(value) }
    }

    @objc func copy(_ sender: Any?) { copy(table.selectedRow, to: .general) }

    @objc private func copyRow() {
        copy(table.clickedRow >= 0 ? table.clickedRow : table.selectedRow, to: .general)
    }

    func numberOfRows(in tableView: NSTableView) -> Int { entries.count }

    func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
        let item = entries[row]
        if column === table.tableColumns[0] {
            let cell = NSTableCellView()
            let sample = Swatch(item.color)
            sample.place(4, 8, 23, 23)
            let title = Chrome.label(item.name)
            title.place(38, 10, 96, 19)
            cell.textField = title
            cell.add(sample, title)
            cell.toolTip = "Copy \(item.name)"
            return cell
        }
        let isHex = column === table.tableColumns[2]
        let value = Chrome.label(
            isHex ? (hex(row) ?? "—") : item.token, color: isHex ? .labelColor : .secondaryLabelColor)
        value.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
        value.alignment = isHex ? .right : .left
        value.toolTip = "NSColor." + item.token
        let cell = NSTableCellView(frame: NSRect(x: 0, y: 0, width: column?.width ?? 0, height: table.rowHeight))
        let h = ceil(value.fittingSize.height)
        value.place(0, (table.rowHeight - h) / 2, cell.bounds.width, h)
        value.autoresizingMask = [.width, .minYMargin, .maxYMargin]
        cell.textField = value
        cell.addSubview(value)
        return cell
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let compact = w < 520
        let name = compact ? w - 106 : min(230, floor(w * 0.34))
        let widths = [name, compact ? 0 : w - name - 110, compact ? 106 : 110]
        table.place(0, headingHeight, w, height - headingHeight)
        rule.place(0, headingHeight - 1, w, 1)
        var x: CGFloat = 0
        for (index, column) in table.tableColumns.enumerated() {
            let width = widths[index]
            if column.isHidden != (width == 0) { column.isHidden = width == 0 }
            if width > 0 && column.width != width { column.width = width }
            let inset: CGFloat = index == 0 ? 4 : 0
            titles[index].isHidden = width == 0
            titles[index].place(x + inset, 0, width - inset, 18)
            x += width
        }
    }
}

private final class Swatch: NSView {
    let color: NSColor
    init(_ color: NSColor) {
        self.color = color
        super.init(frame: .zero)
        setAccessibilityElement(false)
    }
    required init?(coder: NSCoder) { nil }
    override func draw(_ dirtyRect: NSRect) {
        let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 6, yRadius: 6)
        color.setFill()
        path.fill()
        NSColor.separatorColor.setStroke()
        path.stroke()
    }
}
