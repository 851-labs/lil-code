import AppKit

/// A flat source list lets pending requests stay in their project's section
/// even when the user has collapsed its ordinary conversations.
final class Sidebar: MaterialPane, NSTableViewDataSource, NSTableViewDelegate {
    static let defaultWidth: CGFloat = 254
    let toggle = GlassButton("sidebar.left", "Toggle sidebar  ⌃⌘S")
    let commands = GlassButton("command", "Command palette  ⌘K")
    var showTimestamps = true {
        didSet { if oldValue != showTimestamps { update(force: true) } }
    }
    var focusEditor: () -> Void = {}
    var revealRequest: () -> Void = {}

    private let model: ConversationModel
    private let list = NSTableView()
    private let column = NSTableColumn(identifier: .init("Threads"))
    private lazy var scroll = scrollView(list)
    private var collapsed: Set<String>
    private var rows = [Item]()
    private var previous = [Summary]()
    private var selection: UUID?
    private var updating = false

    private enum Item {
        case newThread
        case heading(String)
        case project(String, Int)
        case thread(UUID)
    }

    private struct Summary: Equatable {
        let id: UUID
        let phase: Phase
        let unread: Bool
        let drafted: Bool
    }

    init(model: ConversationModel) {
        self.model = model
        collapsed = Set(model.projects.dropFirst(2))
        super.init()
        list.headerView = nil
        list.style = .sourceList
        list.rowSizeStyle = .custom
        list.intercellSpacing = .zero
        list.backgroundColor = .clear
        list.floatsGroupRows = false
        list.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
        list.allowsMultipleSelection = false
        list.setAccessibilityLabel("Projects and threads")
        list.addTableColumn(column)
        list.delegate = self
        list.dataSource = self
        list.target = self
        list.action = #selector(activate)
        add(toggle, commands, scroll)
        update(force: true)
    }
    required init?(coder: NSCoder) { nil }

    func advance(_ delta: Int) {
        let ids = rows.compactMap { item -> UUID? in
            if case .thread(let id) = item { return id }
            return nil
        }
        guard !ids.isEmpty else { return }
        let current = ids.firstIndex { $0 == model.selected } ?? (delta > 0 ? -1 : 0)
        model.perform(.select(ids[(current + delta + ids.count) % ids.count]))
    }

    func timestamp(for thread: Conversation) -> String {
        guard showTimestamps, thread.phase == .idle, !thread.unread, thread.draft.text.isEmpty else { return "" }
        return thread.age
    }

    func update(force: Bool = false) {
        let next = model.threads.map {
            Summary(id: $0.id, phase: $0.phase, unread: $0.unread, drafted: !$0.draft.text.isEmpty)
        }
        let switched = model.selected != selection
        guard force || switched || next != previous else { return }
        updating = true
        defer { updating = false }
        selection = model.selected
        let expanded = switched && collapsed.remove(model.project) != nil
        if force || expanded || next != previous {
            previous = next
            rows = [.newThread]
            let pinned = model.threads.filter(\.pinned)
            if !pinned.isEmpty {
                rows.append(.heading("Pinned"))
                rows += pinned.map { .thread($0.id) }
            }
            rows.append(.heading("Projects"))
            for project in model.projects {
                let items = model.threads.filter { !$0.pinned && $0.project == project }
                rows.append(.project(project, items.count))
                let closed = collapsed.contains(project)
                for item in items where !closed || item.phase != .idle { rows.append(.thread(item.id)) }
            }
            list.reloadData()
        }

        let selected = rows.firstIndex { item in
            switch item {
            case .newThread: return selection == nil
            case .thread(let id): return selection == id
            default: return false
            }
        }
        if let selected {
            if selected != list.selectedRow {
                list.selectRowIndexes(IndexSet(integer: selected), byExtendingSelection: false)
            }
            if switched { list.scrollRowToVisible(selected) }
        } else {
            list.deselectAll(nil)
        }
    }

    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }

    func tableView(_ tableView: NSTableView, isGroupRow row: Int) -> Bool {
        if case .heading = rows[row] { return true }
        return false
    }

    func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
        switch rows[row] {
        case .newThread, .project: 28
        case .thread: 27
        case .heading: 26
        }
    }

    func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
        switch rows[row] {
        case .newThread, .thread: true
        case .heading, .project: false
        }
    }

    func tableViewSelectionDidChange(_ notification: Notification) {
        let row = list.selectedRow
        guard !updating, rows.indices.contains(row) else { return }
        let byKey = window?.firstResponder === list && NSApp.currentEvent?.type == .keyDown
        switch rows[row] {
        case .newThread: model.perform(.new(model.project))
        case .thread(let id):
            model.perform(.select(id))
            if case .waiting = model.current?.phase { revealRequest() }
        default: return
        }
        if byKey { window?.makeFirstResponder(list) } else { focusEditor() }
    }

    @objc private func activate() {
        let row = list.clickedRow
        guard rows.indices.contains(row) else { return }
        switch rows[row] {
        case .project(let project, _): toggleProject(project)
        case .newThread, .thread: focusEditor()
        case .heading: break
        }
    }

    private func toggleProject(_ project: String) {
        if !collapsed.insert(project).inserted { collapsed.remove(project) }
        update(force: true)
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        let cell = SidebarCell()
        switch rows[row] {
        case .heading(let name):
            cell.title.stringValue = name
            cell.isHeading = true
            cell.title.font = .systemFont(ofSize: NSFont.smallSystemFontSize, weight: .semibold)
            cell.title.textColor = .secondaryLabelColor
        case .newThread:
            cell.title.stringValue = "New thread"
            cell.leading.image = NSImage(systemSymbolName: "square.and.pencil", accessibilityDescription: nil)
            cell.detail.stringValue = "⌘N"
            cell.toolTip = "New thread  ⌘N"
        case .project(let name, let count):
            let closed = collapsed.contains(name)
            cell.title.stringValue = name
            cell.leading.image = NSImage(systemSymbolName: "folder", accessibilityDescription: nil)
            cell.detail.stringValue = closed ? String(count) : ""
            cell.toolTip = (closed ? "Expand " : "Collapse ") + name
            cell.addProjectButtons(
                expanded: !closed,
                toggle: { [weak self] in
                    self?.toggleProject(name)
                },
                create: { [weak self] in
                    guard let self else { return }
                    model.perform(.new(name))
                    focusEditor()
                })
        case .thread(let id):
            guard let thread = model.threads.first(where: { $0.id == id }) else { return nil }
            cell.title.stringValue = thread.title
            cell.indented = true
            if thread.pinned {
                cell.leading.image = NSImage(systemSymbolName: "pin", accessibilityDescription: nil)
                cell.leading.contentTintColor = .secondaryLabelColor
            }
            let symbol: (name: String, color: NSColor, state: String)?
            switch thread.phase {
            case .streaming: symbol = ("waveform", .controlAccentColor, "Streaming")
            case .waiting: symbol = ("exclamationmark.bubble", .systemOrange, "Needs approval")
            case .failed: symbol = ("exclamationmark.triangle", .systemRed, "Failed")
            case .idle where !thread.draft.text.isEmpty: symbol = ("pencil", .secondaryLabelColor, "Draft")
            case .idle where thread.unread: symbol = ("circle.fill", .controlAccentColor, "Unread")
            case .idle: symbol = nil
            }
            let state = symbol?.state ?? (showTimestamps ? thread.age : "Idle")
            cell.detail.stringValue = timestamp(for: thread)
            if let symbol {
                cell.unread = symbol.name == "circle.fill"
                cell.status.image = NSImage(systemSymbolName: symbol.name, accessibilityDescription: symbol.state)
                cell.status.contentTintColor = symbol.color
            }
            cell.toolTip = "\(thread.title), \(thread.project), \(state)"
            cell.setAccessibilityHelp(state)
        }
        cell.setAccessibilityLabel(cell.toolTip ?? cell.title.stringValue)
        return cell
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        if toggle.superview === self { toggle.place(w - 44, 8, 36, 36) }
        if commands.superview === self { commands.place(w - 86, 8, 36, 36) }
        scroll.place(0, 58, w, bounds.height - 58)
        list.sizeLastColumnToFit()
    }
}

private final class SidebarCell: NSTableCellView {
    let title = NSTextField(labelWithString: "")
    let leading = NSImageView()
    let detail = NSTextField(labelWithString: "")
    let status = NSImageView()
    var isHeading = false
    var indented = false
    var unread = false
    private var disclosure: NSButton?
    private var plus: NSButton?
    private var toggle: (() -> Void)?
    private var create: (() -> Void)?

    init() {
        super.init(frame: .zero)
        textField = title
        imageView = leading
        title.lineBreakMode = .byTruncatingTail
        title.font = .systemFont(ofSize: NSFont.systemFontSize)
        leading.contentTintColor = .controlAccentColor
        detail.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        detail.textColor = .secondaryLabelColor
        detail.alignment = .right
        add(leading, title, detail, status)
    }
    required init?(coder: NSCoder) { nil }

    func addProjectButtons(expanded: Bool, toggle: @escaping () -> Void, create: @escaping () -> Void) {
        self.toggle = toggle
        self.create = create
        let arrow = NSButton(title: "", target: self, action: #selector(toggleFolder))
        arrow.setButtonType(.onOff)
        arrow.bezelStyle = .disclosure
        arrow.state = expanded ? .on : .off
        arrow.toolTip = toolTip
        arrow.setAccessibilityLabel(toolTip)
        let name = "New thread in \(title.stringValue)"
        let image = NSImage(systemSymbolName: "plus", accessibilityDescription: name)!
        let addThread = NSButton(image: image, target: self, action: #selector(newThread))
        addThread.isBordered = false
        addThread.toolTip = name
        addThread.setAccessibilityLabel(name)
        disclosure = arrow
        plus = addThread
        add(arrow, addThread)
    }
    @objc private func toggleFolder() { toggle?() }
    @objc private func newThread() { create?() }

    override func layout() {
        super.layout()
        let h = bounds.height
        var start: CGFloat = isHeading ? 14 : 0
        if let disclosure {
            disclosure.place(0, (h - 18) / 2, 16, 18)
            start = 17
        }
        if leading.image != nil {
            leading.place(start, (h - 16) / 2, 16, 16)
            start += 21
        } else if indented {
            start += 38
        }
        var end = bounds.width
        if let plus {
            end -= 24
            plus.place(end, (h - 24) / 2, 24, 24)
        }
        if status.image != nil {
            let side: CGFloat = unread ? 8 : 15
            status.place(end - 8 - side / 2, (h - side) / 2, side, side)
            end -= 21
        }
        if !detail.stringValue.isEmpty {
            let size = detail.fittingSize
            detail.place(end - size.width, (h - size.height) / 2, size.width, size.height)
            end -= size.width + 4
        }
        let height = title.fittingSize.height
        title.place(start, (h - height) / 2, end - start, height)
    }
}
