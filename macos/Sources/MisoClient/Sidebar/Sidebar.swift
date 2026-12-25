import AppKit
import MisoMacUI

private final class SidebarHeader: Surface {
    var backgroundMenu: () -> NSMenu? = { nil }
    override func menu(for event: NSEvent) -> NSMenu? { backgroundMenu() }
}

package final class Sidebar: MaterialPane {
    package static let defaultWidth: CGFloat = 254
    package let toggle = ToolbarPanelButton("sidebar.left", Shortcut.sidebar.help("Toggle sidebar"))
    package let model: ConversationModel
    let list = NavigationList<SidebarRow.Item>("Threads")
    private(set) lazy var drag = SidebarDrag(sidebar: self)
    private let header = SidebarHeader()
    var nameHost: Popper?
    var editor: SidebarNameEditor? {
        guard let nameHost, nameHost.isPresented else { return nil }
        return nameHost.content as? SidebarNameEditor
    }
    private var profile: ConnectedState.Profile?
    var canOrganize: Bool {
        guard let state = model.connection?.state else { return true }
        return !state.locked && state.directory != nil
    }
    private var showsActions = false
    let newThread = ActionButton(
        "square.and.pencil", "New Thread", tip: Shortcut.newThread.help("New Thread"), style: .ghost,
        size: .large)
    private var organizing = false
    private var notice: NSTextField?
    private var selection: UUID?
    private var selectedGroup: SidebarGroup?
    private(set) var rows: [SidebarRow] = []
    private(set) var arrangement = SidebarLayout()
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

    package init(model: ConversationModel) {
        self.model = model
        super.init()
        if model.connection != nil {
            arrangement.properties = [.host, .timestamp, .status, .worktree]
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
        list.navigatesHeadings = true
        list.menuForItem = { [weak self] in self?.contextMenu(for: $0) }
        list.onDrag = { [weak self] item, event in
            if case .thread(let id) = item { self?.drag.start(id, event: event) }
        }
        registerForDraggedTypes([SidebarDrag.type])
        content.add(list, toggle)
        header.backgroundMenu = { [weak self] in self?.contextMenu(for: nil) }
        header.addSubview(newThread)
        newThread.alignment = .left
        newThread.toolTip = nil
        newThread.setAccessibilityHelp(Shortcut.newThread.hint)
        newThread.setAccessibilityLabel("New Thread")
        newThread.invoke = { [weak self] in
            self?.model.perform(.newThread)
            self?.focusEditor()
        }
        setSidebarHeader(header, height: 40)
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

    package func update(reveal id: UUID? = nil) {
        guard !organizing else { return }
        let enabled = model.connection?.state.locked != true
        if newThread.isEnabled != enabled { newThread.isEnabled = enabled }
        let live = model.connection?.state
        list.rowActionsEnabled = canOrganize
        if live?.profile != profile {
            profile = live?.profile
            arrangement.collapsed = [.archived]
            selectedGroup = nil
            editor?.dismiss()
            nameHost = nil
        }
        if !canOrganize {
            editor?.dismiss()
            nameHost = nil
        }
        if let directory = live?.directory {
            arrangement.grouping = directory.grouping
        }
        // Replying from Archived can move a thread without changing its ID.
        let current = model.current
        let group = current.map(arrangement.parent(of:))
        let switched = model.selected != selection || group != selectedGroup
        if switched, let current { arrangement.reveal(current) }
        if let id = drag.source, !canOrganize || !model.threads.contains(where: { $0.id == id && !$0.archived }) {
            drag.cancel(refresh: false)
        }
        let next = arrangement.rows(for: model, includingDropTargets: drag.source != nil)
        let supportsActions = model.connection == nil || live?.directory != nil
        let changed = supportsActions != showsActions || next != rows
        guard switched || changed || id != nil else { return }
        let sameOrder =
            changed && showsActions == supportsActions && next.count == rows.count
            && next.indices.allSatisfy { rows[$0].item == next[$0].item }
        showsActions = supportsActions
        selection = model.selected
        selectedGroup = group
        let selected = selection.map(SidebarRow.Item.thread)
        let reveal = id.map(SidebarRow.Item.thread) ?? (switched ? selected : nil)
        if !changed {
            list.apply(list.items, selected: selected, reveal: reveal)
            return
        }
        // A long list usually has only one or two distinct harness names.
        var symbols = [String: String]()
        var items: [NavigationItem<SidebarRow.Item>]
        if sameOrder, list.items.count == next.count {
            // Only a few details change when selecting a conversation.
            // Retain the other entries, including their action and VoiceOver labels.
            items = list.items
            for i in next.indices where rows[i] != next[i] {
                items[i] = next[i].navigationItem(
                    parent: items[i].parent, allowsActions: showsActions, symbols: &symbols)
            }
        } else {
            visibleThreads = next.compactMap { row in
                if case .thread(let id) = row.item { return id }
                return nil
            }
            var parent: SidebarRow.Item?
            items = next.map { row in
                let item = row.navigationItem(parent: parent, allowsActions: showsActions, symbols: &symbols)
                if case .group = row.item { parent = row.item }
                return item
            }
        }
        rows = next
        list.apply(items, selected: selected, reveal: reveal, animated: drag.source == nil)
    }

    package func toggleGroup(_ group: SidebarGroup) {
        if !arrangement.collapsed.insert(group).inserted { arrangement.collapsed.remove(group) }
        update()
    }

    package func groupBy(_ mode: SidebarGrouping) {
        guard canOrganize, arrangement.grouping != mode else { return }
        arrangement.grouping = mode
        arrangement.collapsed.remove(.main)
        // The optimistic snapshot is published synchronously to every window.
        // Build this window's rows once, after revealing its selected group.
        organizing = true
        model.connection?.send(.organize(.group(mode)))
        organizing = false
        if let current = model.current { arrangement.reveal(current) }
        update()
    }

    func toggleProperty(_ property: SidebarProperty) {
        if !arrangement.properties.insert(property).inserted { arrangement.properties.remove(property) }
        if property == .timestamp { timestampChanged(showTimestamps) }
        update()
    }

    package func organize(_ change: ThreadOrganization, reveal id: UUID? = nil) {
        guard canOrganize else { return }
        organizing = true
        model.perform(.organize(change))
        organizing = false
        if let id, let thread = model.threads.first(where: { $0.id == id }) {
            arrangement.reveal(thread)
        }
        update(reveal: id)
    }

    func showNotice(_ message: String) {
        notice?.removeFromSuperview()
        let field = label(message, NSFont.smallSystemFontSize)
        field.alignment = .center
        field.drawsBackground = true
        field.backgroundColor = .windowBackgroundColor
        field.maximumNumberOfLines = 2
        field.lineBreakMode = .byWordWrapping
        content.addSubview(field)
        notice = field
        needsLayout = true
        NSAccessibility.post(
            element: self, notification: .announcementRequested,
            userInfo: [
                .announcement: message, .priority: NSAccessibilityPriorityLevel.medium.rawValue,
            ])
        Task { [weak self, weak field] in
            try? await Task.sleep(for: .seconds(5))
            guard let self, let field, notice === field else { return }
            field.removeFromSuperview()
            notice = nil
        }
    }

    package override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation { drag.update(sender) }
    package override func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation { drag.update(sender) }
    package override func draggingExited(_ sender: (any NSDraggingInfo)?) { drag.leave() }
    package override func prepareForDragOperation(_ sender: any NSDraggingInfo) -> Bool { drag.accepts(sender) }
    package override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        guard drag.accepts(sender) else { return false }
        return drag.drop(at: convert(sender.draggingLocation, from: nil))
    }
    package override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil { drag.cancel(refresh: false) }
        super.viewWillMove(toWindow: newWindow)
    }

    package override func layout() {
        super.layout()
        let bar = ToolbarLayout(in: window)
        if toggle.superview === content { bar.position(toggle, x: 12) }
        newThread.place(10, 4, bounds.width - 20, 32)
        layoutSidebar(list, below: bar.height + 40)
        notice?.place(8, bounds.height - 50, bounds.width - 16, 42)
    }
}
