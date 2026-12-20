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
            if case .custom(let id) = group, let index = model.sections.firstIndex(where: { $0.id == id }) {
                menu.item("Rename Section…", "pencil") { [weak self] in self?.promptForSection(renaming: id) }
                menu.item("Move Up", "arrow.up", enabled: index > 0) { [weak self] in
                    self?.organize(.reorder(id, by: -1))
                }
                menu.item("Move Down", "arrow.down", enabled: index + 1 < model.sections.count) { [weak self] in
                    self?.organize(.reorder(id, by: 1))
                }
                menu.divide()
                menu.item("Remove Section", "trash") { [weak self] in self?.organize(.remove(id)) }
                menu.divide()
            }
            let closed = arrangement.collapsed.contains(group)
            menu.item(closed ? "Expand" : "Collapse", closed ? "chevron.right" : "chevron.down") { [weak self] in
                self?.toggleGroup(group)
            }
            if !group.isSection {
                menu.item("New Thread", "square.and.pencil") { [weak self] in self?.startThread(in: group) }
            }
            menu.divide()
        case .thread(let id):
            if model.connection == nil, let thread = model.threads.first(where: { $0.id == id }) {
                threadActions(thread, in: menu)
                menu.divide()
            }
        case nil: break
        }

        if let state = model.connection?.state {
            menu.item("Add Project…", "folder.badge.plus", enabled: !state.locked) { [weak self] in
                self?.model.perform(.addProject)
            }
        } else {
            menu.item("New Section…", "folder.badge.plus") { [weak self] in self?.promptForSection() }
            menu.divide()
            addGrouping(to: menu)
        }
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
            grouping.item(mode.rawValue, symbol, checked: arrangement.grouping == mode) { [weak self] in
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
        destination.item(arrangement.grouping.heading, checked: !pinned && thread.sectionID == nil) {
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
        menu.item("Archive", "archivebox", enabled: thread.phase.canSend) { [weak self] in
            self?.organize(.archive(id, true))
        }
    }

    func promptForSection(renaming id: UUID? = nil, moving thread: UUID? = nil) {
        guard let window, window.attachedSheet == nil else { return }
        let previous = model.sections.first { $0.id == id }
        let sheet = SectionNamePrompt(current: previous, sections: model.sections)
        sheet.present(on: window) { [weak self] name in
            if let id {
                self?.organize(.rename(id, name))
            } else {
                self?.organize(.create(ThreadSection(id: UUID(), name: name), moving: thread), reveal: thread)
            }
        }
    }
}

@MainActor private final class SectionNamePrompt: NSObject, NSTextFieldDelegate {
    private let alert = NSAlert()
    private let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 280, height: 24))
    private let current: ThreadSection?
    private let sections: [ThreadSection]

    init(current: ThreadSection?, sections: [ThreadSection]) {
        self.current = current
        self.sections = sections
        super.init()
        alert.messageText = current == nil ? "New Section" : "Rename Section"
        alert.addButton(withTitle: current == nil ? "Create" : "Rename")
        alert.addButton(withTitle: "Cancel")
        field.placeholderString = "Section name"
        field.setAccessibilityLabel("Section name")
        field.stringValue = current?.name ?? ""
        field.delegate = self
        alert.accessoryView = field
        alert.window.initialFirstResponder = field
        validate()
    }
    private var name: String? {
        ThreadSection.validName(field.stringValue, among: sections, excluding: current?.id)
    }
    private func validate() {
        let valid = name != nil && name != current?.name
        alert.buttons.first?.isEnabled = valid
        field.toolTip = name == nil && !field.stringValue.isEmpty ? "Choose a unique section name" : nil
    }
    func controlTextDidChange(_ notification: Notification) { validate() }
    func present(on window: NSWindow, accept: @escaping (String) -> Void) {
        alert.beginSheetModal(for: window) { [self] result in
            if result == .alertFirstButtonReturn, let name { accept(name) }
        }
        field.selectText(nil)
    }
}
