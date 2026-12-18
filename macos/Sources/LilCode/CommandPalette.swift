import AppKit
import LilCodeUI

struct PaletteAction {
    let title: String
    let icon: String
    let hint: String
    let keywords: String
    let run: @MainActor () -> Void

    init(
        _ title: String, icon: String, hint: String = "", keywords: String = "",
        run: @escaping @MainActor () -> Void
    ) {
        self.title = title
        self.icon = icon
        self.hint = hint
        self.keywords = keywords
        self.run = run
    }
}

/// A reusable AppKit row. The table owns selection, keyboard focus and contrast.
final class SymbolListCell: NSTableCellView {
    private let symbol = NSImageView()
    private let name = NSTextField(labelWithString: "")
    private let detail = NSTextField(labelWithString: "")

    private init() {
        super.init(frame: .zero)
        add(symbol, name, detail)
        imageView = symbol
        textField = name
        detail.textColor = .secondaryLabelColor
        detail.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        detail.alignment = .right
    }
    required init?(coder: NSCoder) { nil }

    static func make(
        in table: NSTableView, symbol: String, title: String, detail: String, path: Bool = false
    ) -> SymbolListCell {
        let identifier = NSUserInterfaceItemIdentifier("SymbolListCell")
        let cell = table.makeView(withIdentifier: identifier, owner: table) as? SymbolListCell ?? SymbolListCell()
        cell.identifier = identifier
        cell.symbol.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        cell.name.stringValue = title
        cell.name.lineBreakMode = path ? .byTruncatingMiddle : .byTruncatingTail
        cell.detail.stringValue = detail
        cell.toolTip = detail.isEmpty ? title : "\(title)  \(detail)"
        cell.needsLayout = true
        return cell
    }

    override func layout() {
        super.layout()
        let width = ceil(detail.fittingSize.width)
        let trailing = bounds.width - width - 4
        symbol.place(4, bounds.midY - 8, 16, 16)
        name.place(26, bounds.midY - 9, trailing - 30, 18)
        detail.place(trailing, bounds.midY - 8, width, 16)
    }
}

/// Mount as the last child of a flipped view. The owner supplies actions for the current context.
final class CommandPalette: Surface, NSSearchFieldDelegate, NSTableViewDataSource, NSTableViewDelegate {
    private let panel: NSView
    private let contents = Surface()
    private let field = NSSearchField()
    private let close = NSButton()
    private let table = NSTableView()
    private lazy var scroll = scrollView(table)
    private let noResults = NSTextField(labelWithString: "No matching commands")
    private var actions: [PaletteAction] = []
    private weak var original: NSResponder?
    private(set) var results: [PaletteAction] = []
    var selected: Int { max(0, table.selectedRow) }

    init() {
        if #available(macOS 26, *) {
            let glass = NSGlassEffectView()
            glass.contentView = contents
            panel = glass
        } else {
            let effect = NSVisualEffectView()
            effect.material = .popover
            effect.blendingMode = .withinWindow
            effect.addSubview(contents)
            panel = effect
        }
        super.init()
        isHidden = true
        field.placeholderString = "Search commands and projects"
        field.controlSize = .large
        field.sendsSearchStringImmediately = true
        field.delegate = self
        field.setAccessibilityLabel("Search commands")
        close.title = ""
        close.image = NSImage(systemSymbolName: "xmark", accessibilityDescription: "Dismiss commands")
        close.imagePosition = .imageOnly
        close.toolTip = "Dismiss commands  Esc"
        close.setAccessibilityLabel("Dismiss commands")
        close.target = self
        close.action = #selector(closePalette)
        if #available(macOS 26, *) { close.borderShape = .circle }
        noResults.textColor = .secondaryLabelColor
        noResults.alignment = .center

        table.headerView = nil
        table.style = .inset
        table.backgroundColor = .clear
        table.rowHeight = 30
        table.allowsEmptySelection = false
        table.allowsMultipleSelection = false
        table.refusesFirstResponder = true
        table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        table.addTableColumn(NSTableColumn(identifier: .init("Command")))
        table.delegate = self
        table.dataSource = self
        table.target = self
        table.action = #selector(chooseRow)
        table.setAccessibilityLabel("Commands")
        contents.add(field, close, scroll, noResults)
        addSubview(panel)
    }
    required init?(coder: NSCoder) { nil }
    override var mouseDownCanMoveWindow: Bool { false }
    override func mouseDown(with event: NSEvent) {
        if !panel.frame.contains(convert(event.locationInWindow, from: nil)) { dismiss() }
    }

    func present(_ actions: [PaletteAction], query: String = "") {
        if isHidden { original = window?.firstResponder }
        self.actions = actions
        field.stringValue = query
        isHidden = false
        filter(query)
        window?.makeFirstResponder(field)
    }

    func dismiss() {
        guard !isHidden else { return }
        isHidden = true
        window?.makeFirstResponder(original)
        original = nil
        actions = []
        results = []
        table.reloadData()
    }

    @objc private func closePalette() { dismiss() }
    @objc private func chooseRow() { execute(table.clickedRow) }

    func numberOfRows(in tableView: NSTableView) -> Int { results.count }
    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        let action = results[row]
        return SymbolListCell.make(in: tableView, symbol: action.icon, title: action.title, detail: action.hint)
    }

    func filter(_ query: String) {
        let terms = query.split(whereSeparator: { $0.isWhitespace })
        results = actions.filter { item in
            let text = item.title + " " + item.hint + " " + item.keywords
            return terms.allSatisfy { text.localizedCaseInsensitiveContains(String($0)) }
        }
        table.reloadData()
        noResults.isHidden = !results.isEmpty
        scroll.isHidden = results.isEmpty
        needsLayout = true
        layoutSubtreeIfNeeded()
        highlight(0)
    }

    func move(_ amount: Int) {
        guard !results.isEmpty else { return }
        highlight((selected + amount % results.count + results.count) % results.count)
    }

    private func highlight(_ row: Int) {
        guard results.indices.contains(row) else {
            field.setAccessibilityHelp(noResults.stringValue)
            return
        }
        table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        table.scrollRowToVisible(row)
        field.setAccessibilityHelp(results[row].title)
    }

    func execute(_ index: Int? = nil) {
        let i = index ?? selected
        guard results.indices.contains(i) else { return }
        let action = results[i]
        dismiss()
        action.run()
    }

    func controlTextDidChange(_ obj: Notification) { filter(field.stringValue) }
    func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
        guard !textView.hasMarkedText() else { return false }
        switch command {
        case #selector(NSResponder.moveUp(_:)): move(-1)
        case #selector(NSResponder.moveDown(_:)): move(1)
        case #selector(NSResponder.insertNewline(_:)): execute()
        case #selector(NSResponder.cancelOperation(_:)): dismiss()
        default: return false
        }
        return true
    }

    override func layout() {
        super.layout()
        let width = min(552, max(1, bounds.width - 28))
        let rowHeight = table.rowHeight + table.intercellSpacing.height
        let height = min(max(40, bounds.height - 152), max(60, CGFloat(min(8, results.count)) * rowHeight))
        let y = max(12, min(bounds.height * 0.19, bounds.height - height - 86))
        panel.place((bounds.width - width) / 2, y, width, height + 62)
        contents.frame = panel.bounds
        field.place(12, 12, width - 62, field.fittingSize.height)
        close.place(width - 42, 12, 30, 30)
        noResults.place(10, height / 2 + 40, width - 20, 22)
        scroll.place(0, 50, width, height)
        table.sizeLastColumnToFit()
    }
}

extension Content {
    func toggleCommands() {
        if palette.isHidden {
            layoutSubtreeIfNeeded()
            palette.present(paletteActions())
        } else {
            palette.dismiss()
        }
    }

    func paletteActions() -> [PaletteAction] {
        var items: [PaletteAction] = [
            PaletteAction("New thread", icon: "square.and.pencil", hint: "⌘N", keywords: "create conversation") {
                [weak self] in
                guard let self else { return }
                model.perform(.new(model.project))
                window?.makeFirstResponder(composer.editor)
            },
            PaletteAction("Settings…", icon: "gearshape", hint: "⌘.", keywords: "preferences general shortcuts") {
                [weak self] in
                self?.openSettings(.general)
            },
            PaletteAction("Manage accounts", icon: "person.crop.circle", keywords: "host connections provider") {
                [weak self] in
                self?.openSettings(.accounts)
            },
            PaletteAction(
                motion.target.x == 0 ? "Show sidebar" : "Hide sidebar", icon: "sidebar.left", hint: "⌃⌘S"
            ) {
                [weak self] in
                self?.toggleSidebar()
            },
        ]
        items.insert(
            PaletteAction(
                reviewing ? "Hide inspector" : "Show inspector", icon: "sidebar.right", hint: "⇧⌘D",
                keywords: "review changes diff files patch"
            ) { [weak self] in
                self?.toggleChanges()
            }, at: 1)
        if let thread = model.current {
            let id = thread.id
            items.append(
                PaletteAction("Jump to latest message", icon: "arrow.down.to.line") { [weak self] in
                    self?.transcript.toLatest()
                })
            if case .waiting = thread.phase {
                items.insert(
                    PaletteAction("Review approval", icon: "checkmark.shield", hint: "⇧⌘R") { [weak self] in
                        self?.transcript.focusReview()
                    }, at: 1)
            }
            if case .failed = thread.phase, model.available {
                items.insert(
                    PaletteAction("Retry failed turn", icon: "arrow.clockwise") { [weak model] in
                        model?.perform(.retry(id))
                    }, at: 1)
            }
            if !thread.phase.canSend {
                items.insert(
                    PaletteAction("Stop current turn", icon: "stop.circle", hint: "⌃⌘.") { [weak model] in
                        if model?.selected == id { model?.perform(.stop) }
                    }, at: 1)
            }
        } else {
            let place: Location = model.draft.location == .local ? .worktree : .local
            items.append(
                PaletteAction(
                    "Use \(place.rawValue)", icon: "arrow.triangle.branch", keywords: "location checkout"
                ) { [weak model] in
                    model?.perform(.location(place))
                })
        }
        for access in Access.allCases where model.draft.access != access {
            items.append(
                PaletteAction(access.rawValue, icon: "checkmark.shield", hint: "Access") { [weak model] in
                    model?.perform(.access(access))
                })
        }
        for project in model.projects {
            items.append(
                PaletteAction("New thread in \(project)", icon: "folder", hint: "Project") { [weak self] in
                    self?.model.perform(.new(project))
                })
        }
        return items
    }
}
