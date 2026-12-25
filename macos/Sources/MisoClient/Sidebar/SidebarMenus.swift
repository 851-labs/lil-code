import AppKit

private final class SidebarMenu: NSMenu {
    private var actions: [Int: () -> Void] = [:]

    init() {
        super.init(title: "")
        autoenablesItems = false
    }
    required init(coder: NSCoder) { super.init(coder: coder) }

    func item(
        _ title: String, _ symbol: String? = nil, checked: Bool = false,
        enabled: Bool = true, perform: @escaping () -> Void
    ) {
        let item = addItem(withTitle: title, action: #selector(activate(_:)), keyEquivalent: "")
        item.target = self
        item.tag = actions.count
        item.image = symbol.flatMap { NSImage(systemSymbolName: $0, accessibilityDescription: nil) }
        item.isEnabled = enabled
        item.state = checked ? .on : .off
        actions[item.tag] = perform
    }
    @objc private func activate(_ sender: NSMenuItem) { actions[sender.tag]?() }

    func submenu(_ title: String, _ symbol: String) -> SidebarMenu {
        let item = addItem(withTitle: title, action: nil, keyEquivalent: "")
        item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        let menu = SidebarMenu()
        item.submenu = menu
        return menu
    }
    func divide() { addItem(.separator()) }
}

extension Sidebar {
    func contextMenu(for item: SidebarRow.Item?) -> NSMenu {
        let menu = SidebarMenu()
        switch item {
        case .group(let group):
            if canOrganize, case .custom(let id) = group,
                let index = model.sections.firstIndex(where: { $0.id == id })
            {
                menu.item("Rename Section…", "pencil") { [weak self] in self?.promptForSection(renaming: id) }
                menu.item("Move Up", "arrow.up", enabled: index > 0) { [weak self] in
                    self?.organize(.reorder(id, by: -1))
                }
                menu.item("Move Down", "arrow.down", enabled: index + 1 < model.sections.count) { [weak self] in
                    self?.organize(.reorder(id, by: 1))
                }
                menu.divide()
                menu.item("Delete Section", "trash") { [weak self] in self?.organize(.remove(id)) }
                menu.divide()
            }
            let closed = arrangement.collapsed.contains(group)
            menu.item(closed ? "Expand" : "Collapse", closed ? "chevron.right" : "chevron.down") { [weak self] in
                self?.toggleGroup(group)
            }
            menu.divide()
        case .thread(let id):
            if canOrganize, let thread = model.threads.first(where: { $0.id == id }) {
                threadActions(thread, in: menu)
                menu.divide()
            }
        case nil: break
        }

        menu.item("New Section…", "folder.badge.plus", enabled: canOrganize) { [weak self] in
            self?.promptForSection()
        }
        menu.divide()
        addGrouping(to: menu)
        addProperties(to: menu)
        return menu
    }

    private func addGrouping(to menu: SidebarMenu) {
        let grouping = menu.submenu("Grouping", "rectangle.3.group")
        for mode in SidebarGrouping.allCases {
            let symbol =
                switch mode {
                case .none: "rectangle.slash"
                case .project: "folder"
                case .host: "desktopcomputer"
                }
            grouping.item(mode.rawValue, symbol, checked: arrangement.grouping == mode, enabled: canOrganize) {
                [weak self] in
                self?.groupBy(mode)
            }
        }
    }

    private func addProperties(to menu: SidebarMenu) {
        let properties = menu.submenu("Properties", "list.bullet")
        for property in SidebarProperty.allCases {
            if property == .status { properties.divide() }
            let symbol =
                switch property {
                case .host: "desktopcomputer"
                case .timestamp: "clock"
                case .status: "bolt.circle"
                case .project: "folder"
                case .branch: "arrow.triangle.branch"
                case .worktree: "square.stack.3d.up"
                }
            properties.item(property.rawValue, symbol, checked: arrangement.properties.contains(property)) {
                [weak self] in self?.toggleProperty(property)
            }
        }
    }

    private func threadActions(_ thread: Conversation, in menu: SidebarMenu) {
        let id = thread.id
        menu.item("Rename…", "pencil") { [weak self] in self?.promptForThread(id) }
        if thread.archived {
            menu.item("Restore", "arrow.uturn.backward") { [weak self] in
                self?.organize(.archive(id, false), reveal: id)
            }
            return
        }
        let pinned = thread.pinned
        menu.item(pinned ? "Unpin" : "Pin", pinned ? "pin.slash" : "pin") { [weak self] in
            self?.organize(.pin(id, !pinned), reveal: id)
        }
        let destination = menu.submenu("Move to Section", "folder")
        destination.item("None", checked: !pinned && thread.sectionID == nil) {
            [weak self] in
            self?.organize(.move(id, to: nil), reveal: id)
        }
        for section in model.sections {
            destination.item(section.name, checked: !pinned && thread.sectionID == section.id) { [weak self] in
                self?.organize(.move(id, to: section.id), reveal: id)
            }
        }
        destination.divide()
        destination.item("New Section…", "folder.badge.plus") { [weak self] in self?.promptForSection(moving: id) }
        let group = arrangement.parent(of: thread)
        if group.keepsMemberOrder {
            let order: [UUID] = list.items.compactMap { item in
                guard item.parent == .group(group), case .thread(let key) = item.id else { return nil }
                return key
            }
            if let index = order.firstIndex(of: id), order.count > 1 {
                for step in [-1, 1] {
                    let target = step < 0 ? index - 1 : index + 2
                    let anchor = order.indices.contains(target) ? order[target] : nil
                    let section = thread.sectionID
                    menu.item(
                        step < 0 ? "Move Up" : "Move Down", step < 0 ? "arrow.up" : "arrow.down",
                        enabled: order.indices.contains(index + step)
                    ) { [weak self] in
                        let change: ThreadOrganization =
                            pinned
                            ? .insertPinned(id, before: anchor) : .move(id, to: section, before: anchor)
                        self?.organize(change, reveal: id)
                    }
                }
            }
        }
        menu.item("Archive", "archivebox", enabled: thread.phase.canSend && !thread.needsReview) { [weak self] in
            self?.organize(.archive(id, true))
        }
    }

}
