import AppKit
import LilCodeUI

/// Foundation reference tables share the guide's scroll view. A width of
/// zero removes an optional column without changing row selection.
class ReferenceTable: Surface, NSTableViewDataSource {
    let table = NSTableView()
    var copied: (String) -> Void = { _ in }
    var copyValue: (Int) -> String? = { _ in nil }
    private let titles: [NSTextField]
    private let rule = Chrome.separator()
    private let headingHeight: CGFloat = 28
    private let rowCount: Int
    private let columns: (CGFloat) -> [CGFloat]
    var height: CGFloat { headingHeight + CGFloat(rowCount) * table.rowHeight }

    init(
        _ name: String, titles: [String], rows: Int, rowHeight: CGFloat = 39,
        columns: @escaping (CGFloat) -> [CGFloat]
    ) {
        self.titles = titles.map { Chrome.label($0, 12, color: .secondaryLabelColor, weight: .medium) }
        self.rowCount = rows
        self.columns = columns
        super.init()
        table.style = .plain
        table.backgroundColor = .clear
        table.rowHeight = rowHeight
        table.intercellSpacing = .zero
        table.headerView = nil
        table.gridStyleMask = [.solidHorizontalGridLineMask]
        table.gridColor = .separatorColor
        table.columnAutoresizingStyle = .noColumnAutoresizing
        table.setAccessibilityLabel(name)
        for title in self.titles {
            let column = NSTableColumn(identifier: .init(title.stringValue))
            column.title = title.stringValue
            column.minWidth = 0
            column.resizingMask = []
            table.addTableColumn(column)
            addSubview(title)
        }
        self.titles.last?.alignment = .right
        table.dataSource = self
        table.target = self
        table.action = #selector(copyRow)
        table.doubleAction = #selector(copyRow)
        add(table, rule)
    }
    required init?(coder: NSCoder) { nil }

    func copy(_ row: Int, to board: NSPasteboard) {
        guard (0..<rowCount).contains(row), let value = copyValue(row) else { return }
        board.clearContents()
        if board.setString(value, forType: .string) { copied(value) }
    }

    @objc func copy(_ sender: Any?) { copy(table.selectedRow, to: .general) }

    @objc private func copyRow() {
        copy(table.clickedRow >= 0 ? table.clickedRow : table.selectedRow, to: .general)
    }

    func numberOfRows(in tableView: NSTableView) -> Int { rowCount }

    func cell(_ value: NSTextField, in column: NSTableColumn, inset: CGFloat = 0) -> NSTableCellView {
        let cell = NSTableCellView(frame: NSRect(x: 0, y: 0, width: column.width, height: table.rowHeight))
        let h = ceil(value.fittingSize.height)
        value.place(inset, (table.rowHeight - h) / 2, cell.bounds.width - inset, h)
        value.autoresizingMask = [.width, .minYMargin, .maxYMargin]
        cell.textField = value
        cell.addSubview(value)
        return cell
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        guard w > 0 else { return }
        let widths = columns(w)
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
