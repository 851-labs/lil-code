import AppKit
import LilCodeUI

private final class SidebarList: NSTableView {
    var menuAtRow: (Int) -> NSMenu? = { _ in nil }

    override func menu(for event: NSEvent) -> NSMenu? {
        menuAtRow(row(at: convert(event.locationInWindow, from: nil)))
    }
}

final class Sidebar: MaterialPane, NSTableViewDataSource, NSTableViewDelegate {
    static let defaultWidth: CGFloat = 254
    let toggle = GlassButton("sidebar.left", "Toggle sidebar  ⌃⌘S")
    let model: ConversationModel
    private let list = SidebarList()
    private lazy var scroll = scrollView(list)
    private var updating = false
    private var selection: UUID?
    private var selectedGroup: SidebarGroup?
    private(set) var rows: [SidebarRow] = []
    private(set) var arrangement: SidebarLayout
    var focusEditor: () -> Void = {}
    var revealRequest: () -> Void = {}
    var timestampChanged: (Bool) -> Void = { _ in }
    var showTimestamps: Bool {
        get { arrangement.properties.contains(.timestamp) }
        set {
            if showTimestamps != newValue { toggleProperty(.timestamp) }
        }
    }

    init(model: ConversationModel) {
        self.model = model
        arrangement = SidebarLayout(projects: model.projects)
        super.init()
        list.headerView = nil
        list.style = .plain
        list.intercellSpacing = .zero
        list.rowSizeStyle = .custom
        list.backgroundColor = .clear
        list.selectionHighlightStyle = .none
        list.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        list.allowsMultipleSelection = false
        list.setAccessibilityLabel("Projects and threads")
        list.addTableColumn(NSTableColumn(identifier: .init("Threads")))
        list.delegate = self
        list.dataSource = self
        list.target = self
        list.action = #selector(activate)
        list.menuAtRow = { [weak self] index in
            guard let self else { return nil }
            return contextMenu(for: rows.indices.contains(index) ? rows[index].item : nil)
        }
        content.add(toggle, scroll)
        update()
    }
    required init?(coder: NSCoder) { nil }

    func advance(_ delta: Int) {
        let ids = rows.compactMap { row -> UUID? in
            if case .thread(let id) = row.item { return id }
            return nil
        }
        guard !ids.isEmpty else { return }
        let current = ids.firstIndex { $0 == model.selected } ?? (delta > 0 ? -1 : 0)
        model.perform(.select(ids[(current + delta + ids.count) % ids.count]))
    }

    func timestamp(for thread: Conversation) -> String { arrangement.timestamp(for: thread) }

    func update() {
        // Replying from Archived can move a thread without changing its ID.
        let current = model.current
        let group = current.map(arrangement.parent(of:))
        let switched = model.selected != selection || group != selectedGroup
        if switched, let current { arrangement.reveal(current) }
        let next = arrangement.rows(for: model)
        guard switched || next != rows else { return }
        updating = true
        defer { updating = false }
        selection = model.selected
        selectedGroup = group
        let selected = selection.map(SidebarRow.Item.thread) ?? .newThread
        if rows != next {
            rows = next
            list.reloadData()
        }
        if let index = rows.firstIndex(where: { $0.item == selected }) {
            if index != list.selectedRow {
                list.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
            }
            if switched && scroll.contentSize.height > 0 { list.scrollRowToVisible(index) }
        } else {
            list.deselectAll(nil)
        }
        list.enumerateAvailableRowViews { view, index in
            (view.view(atColumn: 0) as? SidebarCell)?.setSelected(index == self.list.selectedRow)
        }
    }

    func toggleGroup(_ group: SidebarGroup) {
        if !arrangement.collapsed.insert(group).inserted { arrangement.collapsed.remove(group) }
        update()
    }

    func groupBy(_ mode: SidebarGrouping) {
        arrangement.grouping = mode
        arrangement.collapsed.remove(.main)
        if let current = model.current { arrangement.reveal(current) }
        update()
    }

    func toggleProperty(_ property: SidebarProperty) {
        if !arrangement.properties.insert(property).inserted { arrangement.properties.remove(property) }
        if property == .timestamp { timestampChanged(showTimestamps) }
        update()
    }

    func organize(_ change: ThreadOrganization, reveal id: UUID? = nil) {
        model.perform(.organize(change))
        if let id, let thread = model.threads.first(where: { $0.id == id }) {
            arrangement.reveal(thread)
        }
        update()
        if let id, scroll.contentSize.height > 0, let index = rows.firstIndex(where: { $0.item == .thread(id) }) {
            list.scrollRowToVisible(index)
        }
    }

    func startThread(in group: SidebarGroup) {
        switch group {
        case .project(let project): model.perform(.new(project))
        case .host(let host):
            model.perform(.new(model.project))
            model.perform(.host(host))
        default: return
        }
        focusEditor()
    }

    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }

    func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat { rows[row].height }

    func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
        if case .group = rows[row].item { return false }
        return true
    }

    func tableViewSelectionDidChange(_ notification: Notification) {
        let row = list.selectedRow
        guard !updating, rows.indices.contains(row) else { return }
        let byKey = window?.firstResponder === list && NSApp.currentEvent?.type == .keyDown
        switch rows[row].item {
        case .newThread: model.perform(.new(model.project))
        case .thread(let id):
            model.perform(.select(id))
            if case .waiting = model.current?.phase { revealRequest() }
        case .group: return
        }
        if byKey { window?.makeFirstResponder(list) } else { focusEditor() }
    }

    @objc private func activate() {
        let index = list.clickedRow
        guard rows.indices.contains(index) else { return }
        if case .group = rows[index].item { return }
        focusEditor()
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        let cell = list.makeView(withIdentifier: SidebarCell.reuseID, owner: self) as? SidebarCell ?? SidebarCell()
        let item = rows[row]
        cell.configure(item, selected: item.item == (model.selected.map(SidebarRow.Item.thread) ?? .newThread)) {
            [weak self] action in
            guard let self else { return }
            switch (action, item.item) {
            case (.toggle, .group(let group)): toggleGroup(group)
            case (.add, .group(.main)): promptForSection()
            case (.add, .group(let group)): startThread(in: group)
            case (.pin, .thread(let id)): organize(.pin(id, !item.pinned), reveal: id)
            case (.archive, .thread(let id)):
                organize(.archive(id, !item.archived), reveal: item.archived ? id : nil)
            default: break
            }
        }
        return cell
    }

    override func layout() {
        super.layout()
        if toggle.superview === content { toggle.place(12, 8, 36, 36) }
        let initialLayout = scroll.contentSize.height == 0
        scroll.place(0, 60, bounds.width, bounds.height - 60)
        list.sizeLastColumnToFit()
        if initialLayout, scroll.contentSize.height > 0, list.selectedRow >= 0 {
            list.scrollRowToVisible(list.selectedRow)
        }
    }
}
