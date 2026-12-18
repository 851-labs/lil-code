import AppKit
import LilCodeUI

final class ChangesView: MaterialPane, NSTableViewDataSource, NSTableViewDelegate {
    private enum Row {
        case heading(preexisting: Bool)
        case file(FileChange)
    }
    private let separator = NSBox()
    private let title = label("Changes", 14, .labelColor, .semibold)
    let close = GlassButton("sidebar.right", "Toggle inspector  ⇧⌘D")
    private let empty = label("No changes to review", 14, .secondaryLabelColor)
    private let table = NSTableView()
    private lazy var scroll = scrollView(table)
    private let filename = label("", 13, .labelColor, .medium)
    private let rule = NSBox()
    private let diff = Reading()
    private lazy var patch = scrollView(diff)
    private let note = label("Simulated diff", 12, .secondaryLabelColor)
    private var files: [FileChange] = []
    private var thread: UUID?
    private var selection: [UUID: String] = [:]
    private var rows: [Row] = []
    private var reloading = false
    private var currentFile: FileChange? {
        guard let thread else { return nil }
        return files.first { $0.id == selection[thread] } ?? files.first
    }
    var displayedPatch: String { diff.string }

    override init() {
        super.init()
        for divider in [separator, rule] { divider.boxType = .separator }
        empty.alignment = .center
        note.alignment = .right
        filename.lineBreakMode = .byTruncatingMiddle
        diff.setAccessibilityLabel("Simulated file patch")
        table.headerView = nil
        table.style = .sourceList
        table.backgroundColor = .clear
        table.floatsGroupRows = false
        table.allowsMultipleSelection = false
        table.allowsEmptySelection = false
        table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        table.addTableColumn(NSTableColumn(identifier: .init("Change")))
        table.setAccessibilityLabel("Changed files")
        table.delegate = self
        table.dataSource = self
        add(separator, title, close, empty, scroll, filename, rule, patch, note)
        rebuild()
    }
    required init?(coder: NSCoder) { nil }

    func show(_ item: Conversation?) {
        let changes = item?.changes ?? []
        guard item?.id != thread || changes != files else { return }
        if let id = item?.id, let added = changes.first(where: { !$0.preexisting && !files.contains($0) }),
            thread == id, currentFile?.preexisting == true
        {
            selection[id] = added.id
        }
        thread = item?.id
        files = changes
        rebuild()
    }

    func choose(_ id: String) {
        guard let thread, files.contains(where: { $0.id == id }) else { return }
        selection[thread] = id
        displaySelection()
    }

    private func rebuild() {
        empty.isHidden = !files.isEmpty
        for component in [scroll, filename, rule, patch] { component.isHidden = files.isEmpty }
        rows.removeAll(keepingCapacity: true)
        for before in [false, true] {
            let group = files.filter { $0.preexisting == before }
            guard !group.isEmpty else { continue }
            rows.append(.heading(preexisting: before))
            rows.append(contentsOf: group.map(Row.file))
        }
        // AppKit may select the first file while reloading. Restore the stored
        // choice before treating selection changes as user input.
        reloading = true
        table.reloadData()
        displaySelection()
        reloading = false
    }

    private func displaySelection() {
        let file = currentFile
        if let index = rows.firstIndex(where: {
            if case .file(let item) = $0 { return item.id == file?.id }
            return false
        }), table.selectedRow != index {
            table.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
            table.scrollRowToVisible(index)
        }
        filename.stringValue = file?.path ?? ""
        filename.toolTip = file?.path
        diff.display(Self.coloredPatch(file?.patch ?? ""))
        diff.setSelectedRange(.init(location: 0, length: 0))
        patch.contentView.scroll(to: .zero)
        needsLayout = true
    }

    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }
    func tableView(_ tableView: NSTableView, isGroupRow row: Int) -> Bool {
        if case .heading = rows[row] { return true }
        return false
    }
    func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
        !self.tableView(tableView, isGroupRow: row)
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        switch rows[row] {
        case .heading(let before):
            let header = NSTextField(labelWithString: before ? "Pre-existing" : "During thread")
            header.toolTip =
                before ? "Present before this thread began" : "Observed during the thread, regardless of author"
            return header
        case .file(let change):
            return SymbolListCell.make(
                in: tableView, symbol: "doc.text", title: change.path,
                detail: "+\(change.added)  −\(change.removed)", path: true)
        }
    }

    func tableViewSelectionDidChange(_ notification: Notification) {
        let index = table.selectedRow
        guard !reloading, rows.indices.contains(index), case .file(let item) = rows[index],
            item.id != currentFile?.id
        else { return }
        choose(item.id)
    }

    private static func coloredPatch(_ text: String) -> NSAttributedString {
        let result = NSMutableAttributedString()
        for (i, line) in text.components(separatedBy: "\n").enumerated() {
            let color: NSColor
            switch line.first {
            case "+": color = .systemGreen
            case "-": color = .systemRed
            case "@": color = .systemBlue
            default: color = .labelColor
            }
            result.append(Typeset.text((i == 0 ? "" : "\n") + line, mono: true, color: color))
        }
        let paragraph = NSMutableParagraphStyle()
        paragraph.headIndent = 24
        paragraph.lineSpacing = 4
        result.addAttribute(.paragraphStyle, value: paragraph, range: NSRange(location: 0, length: result.length))
        return result
    }

    // Keep both labels clear of the fixed toggle without relaying out the
    // selected patch on every frame of a slide.
    func positionHeader(visibleWidth: CGFloat) {
        let end = visibleWidth - 60
        note.isHidden = end < 200
        title.place(16, 16, end - (note.isHidden ? 16 : 116), 22)
        note.place(end - 94, 18, 94, 20)
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        positionHeader(visibleWidth: min(w, (superview?.bounds.maxX ?? frame.maxX) - frame.minX))
        if close.superview === self { close.place(w - 48, 8, 36, 36) }
        separator.place(0, 51, w, 1)
        empty.place(12, h / 2 - 12, w - 24, 24)
        guard !rows.isEmpty else { return }
        let listHeight = min(table.rect(ofRow: rows.count - 1).maxY + 8, max(50, h * 0.35))
        scroll.place(1, 56, w - 1, listHeight)
        table.sizeLastColumnToFit()
        let top = 56 + listHeight
        rule.place(0, top, w, 1)
        filename.place(16, top + 15, w - 32, 21)
        patch.place(16, top + 47, w - 30, h - top - 65)
        let width = patch.contentSize.width
        let measured = Typeset.size(diff.attributedString(), width: width)
        diff.place(0, 0, width, max(measured.height, patch.contentSize.height))
    }
}
