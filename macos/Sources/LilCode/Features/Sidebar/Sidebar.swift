import AppKit
import LilCodeUI

final class Sidebar: MaterialPane {
    static let defaultWidth: CGFloat = 254
    let toggle = ToolbarPanelButton("sidebar.left", Shortcut.sidebar.help("Toggle sidebar"))
    let model: ConversationModel
    let list = NavigationList<SidebarRow.Item>("Threads")
    private var organizing = false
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
            guard showTimestamps != newValue else { return }
            if newValue {
                arrangement.properties.insert(.timestamp)
            } else {
                arrangement.properties.remove(.timestamp)
            }
            update()
        }
    }

    init(model: ConversationModel) {
        self.model = model
        arrangement = SidebarLayout(projects: model.projects)
        super.init()
        if model.connection != nil {
            arrangement.grouping = .none
            arrangement.properties = [.timestamp, .status, .worktree]
        }
        list.onSelect = { [weak self] item, source in
            guard let self else { return }
            if model.connection?.state.locked == true {
                list.apply(list.items, selected: selection.map(SidebarRow.Item.thread))
                return
            }
            switch item {
            case .thread(let id):
                model.perform(.select(id))
                if case .waiting = model.current?.phase { revealRequest() }
            case .group: return
            }
            if source == .keyboard { window?.makeFirstResponder(list) } else { focusEditor() }
        }
        list.onDisclosure = { [weak self] item in
            if case .group(let group) = item { self?.toggleGroup(group) }
        }
        list.onAction = { [weak self] item, index in
            guard let self, let row = rows.first(where: { $0.item == item }) else { return }
            switch row.item {
            case .thread(let id) where row.archived: organize(.archive(id, false), reveal: id)
            case .thread(let id) where index == 0: organize(.pin(id, !row.pinned), reveal: id)
            case .thread(let id) where row.canArchive: organize(.archive(id, true))
            default: break
            }
        }
        list.menuForItem = { [weak self] in self?.contextMenu(for: $0) }
        content.add(list, toggle)
        update()
    }
    required init?(coder: NSCoder) { nil }

    private(set) var visibleThreads: [UUID] = []

    func advance(_ delta: Int) {
        let ids = visibleThreads
        guard !ids.isEmpty else { return }
        let current = ids.firstIndex { $0 == model.selected } ?? (delta > 0 ? -1 : 0)
        model.perform(.select(ids[(current + delta + ids.count) % ids.count]))
    }

    func timestamp(for thread: Conversation) -> String { arrangement.timestamp(for: thread) }

    func update(reveal id: UUID? = nil) {
        guard !organizing else { return }
        // Replying from Archived can move a thread without changing its ID.
        let current = model.current
        let group = current.map(arrangement.parent(of:))
        let switched = model.selected != selection || group != selectedGroup
        if switched, let current { arrangement.reveal(current) }
        let next = arrangement.rows(for: model)
        guard switched || next != rows || id != nil else { return }
        selection = model.selected
        selectedGroup = group
        let selected = selection.map(SidebarRow.Item.thread)
        let reveal = id.map(SidebarRow.Item.thread) ?? (switched ? selected : nil)
        rows = next
        visibleThreads = rows.compactMap { row in
            if case .thread(let id) = row.item { return id }
            return nil
        }
        var parent: SidebarGroup?
        let items = rows.map { row in
            let item = row.navigationItem(parent: parent, connected: model.connection != nil)
            if case .group(let group) = row.item { parent = group }
            return item
        }
        list.apply(items, selected: selected, reveal: reveal)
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
        organizing = true
        model.perform(.organize(change))
        organizing = false
        if let id, let thread = model.threads.first(where: { $0.id == id }) {
            arrangement.reveal(thread)
        }
        update(reveal: id)
    }

    override func layout() {
        super.layout()
        let bar = ToolbarLayout(in: window)
        if toggle.superview === content { bar.position(toggle, x: 12) }
        layoutSidebar(list, below: bar.height + 8)
    }
}
