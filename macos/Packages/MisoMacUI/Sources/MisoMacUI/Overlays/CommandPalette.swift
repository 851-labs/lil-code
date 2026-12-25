import AppKit

public struct PaletteAction {
    public let title: String
    public let icon: String
    public let hint: String
    public let keywords: String
    public let run: @MainActor () -> Void

    public init(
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

/// Mount over a flipped content view. Search, keyboard handling and results
/// are shared by the app and previews. The owner supplies contextual actions.
public final class CommandPalette: Surface, NSSearchFieldDelegate {
    private let surface = SearchSurface()
    var panel: NSView { surface.panel }
    var field: NSSearchField { surface.field }
    let list: NavigationList<Int>
    public var query: String { field.stringValue }
    public var prioritizesTitles = false
    private static let rowHeight: CGFloat = 31
    private static let visibleRows = 8
    private let alignment = PanelMotion()
    private let noResults: NSTextField
    private var actions: [PaletteAction] = []
    private weak var original: NSResponder?
    private var matches = [Int]()
    public private(set) var results: [PaletteAction] = []
    public private(set) var selected = 0

    public init(
        placeholder: String = "Search commands and projects", label: String = "Commands",
        emptyMessage: String = "No matching commands"
    ) {
        list = NavigationList(label, style: .menu)
        noResults = NSTextField(labelWithString: emptyMessage)
        super.init()
        isHidden = true
        surface.setUpSearch(
            placeholder: placeholder, label: "Search " + label.lowercased(), results: list, delegate: self)
        (field.cell as? NSSearchFieldCell)?.cancelButtonCell = nil
        noResults.textColor = .secondaryLabelColor
        noResults.alignment = .center

        list.verticalLineScroll = Self.rowHeight
        alignment.changed = { [weak self] in
            guard let self, list.contentView.bounds.origin != alignment.value else { return }
            list.contentView.scroll(to: alignment.value)
            list.reflectScrolledClipView(list.contentView)
        }
        NotificationCenter.default.addObserver(
            self, selector: #selector(cancelAlignment(_:)), name: NSScrollView.willStartLiveScrollNotification,
            object: list)
        NotificationCenter.default.addObserver(
            self, selector: #selector(alignRows(_:)), name: NSScrollView.didEndLiveScrollNotification, object: list
        )
        list.onHighlight = { [weak self] id in
            guard let self, let index = matches.firstIndex(of: id) else { return }
            selected = index
            updateHelp()
        }
        list.onSelect = { [weak self] id, _ in
            guard let self, let index = matches.firstIndex(of: id) else { return }
            execute(index)
        }
        surface.contents.add(field, list, noResults)
        addSubview(panel)
    }
    public required init?(coder: NSCoder) { nil }
    public override var mouseDownCanMoveWindow: Bool { false }
    public override func mouseDown(with event: NSEvent) {
        if !panel.frame.contains(convert(event.locationInWindow, from: nil)) { dismiss() }
    }

    @objc private func cancelAlignment(_ notification: Notification? = nil) {
        alignment.move(to: list.contentView.bounds.origin, in: list, animated: false)
    }

    // Let AppKit handle tracking and momentum. Only settle on a whole row at rest.
    @objc private func alignRows(_ notification: Notification) {
        guard !isHidden, !results.isEmpty, let document = list.documentView else { return }
        let origin = list.contentView.bounds.origin
        let limit = max(0, document.frame.height - list.contentSize.height)
        guard origin.y >= 0, origin.y <= limit else { return }
        let target = (origin.y / Self.rowHeight).rounded() * Self.rowHeight
        cancelAlignment()
        alignment.move(to: CGPoint(x: origin.x, y: min(limit, target)), in: list, animated: true)
    }

    public override func viewWillMove(toWindow newWindow: NSWindow?) {
        if window !== newWindow { OverlayHover.hide(self) }
        super.viewWillMove(toWindow: newWindow)
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if !isHidden { OverlayHover.show(self) }
    }

    public func present(_ actions: [PaletteAction], query: String = "") {
        if isHidden {
            if let editor = window?.firstResponder as? NSTextView, editor.isFieldEditor {
                original = editor.delegate as? NSControl
            } else {
                original = window?.firstResponder
            }
        }
        self.actions = actions
        isHidden = false
        filter(query)
        OverlayHover.show(self)
        window?.makeFirstResponder(field)
    }

    public func dismiss() {
        guard !isHidden else { return }
        cancelAlignment()
        isHidden = true
        OverlayHover.hide(self)
        window?.makeFirstResponder(original)
        original = nil
        actions.removeAll()
        matches.removeAll()
        results.removeAll()
        selected = 0
        list.apply([], selected: nil, animated: false)
    }

    public func filter(_ query: String) {
        cancelAlignment()
        if field.stringValue != query { field.stringValue = query }
        let terms = query.split(whereSeparator: \.isWhitespace)
        if terms.isEmpty {
            matches = Array(actions.indices)
        } else {
            matches = actions.indices.filter { index in
                let item = actions[index]
                let text = item.title + " " + item.hint + " " + item.keywords
                return terms.allSatisfy { text.localizedCaseInsensitiveContains(String($0)) }
            }
        }
        if prioritizesTitles, !terms.isEmpty {
            let name = terms.joined(separator: " ")
            func rank(_ index: Int) -> Int {
                let title = actions[index].title
                if title.localizedCaseInsensitiveCompare(name) == .orderedSame { return 0 }
                if title.range(of: name, options: [.anchored, .caseInsensitive]) != nil { return 1 }
                return title.localizedCaseInsensitiveContains(name) ? 2 : 3
            }
            // Rank once per result, preserving source order within each rank.
            matches = matches.map { ($0, rank($0)) }.sorted { $0.1 < $1.1 }.map(\.0)
        }
        results = matches.map { actions[$0] }
        selected = 0
        noResults.isHidden = !results.isEmpty
        list.isHidden = results.isEmpty
        let rows = matches.map { id in
            let action = actions[id]
            var row = NavigationItem(id, action.title, symbol: action.icon, height: Self.rowHeight)
            row.detail = action.hint
            row.accessibilityLabel = [action.title, action.hint].filter { !$0.isEmpty }.joined(separator: ", ")
            return row
        }
        needsLayout = true
        layoutSubtreeIfNeeded()
        list.apply(rows, selected: matches.first, reveal: matches.first, animated: false)
        updateHelp()
    }

    public func move(_ amount: Int) {
        guard !results.isEmpty else { return }
        cancelAlignment()
        selected = (selected + amount % results.count + results.count) % results.count
        let id = matches[selected]
        list.apply(list.items, selected: id, reveal: id, animated: false)
        updateHelp()
    }

    private func updateHelp() {
        field.setAccessibilityHelp(results.isEmpty ? noResults.stringValue : results[selected].title)
        NSAccessibility.post(element: list, notification: .selectedChildrenChanged)
    }

    public func execute(_ index: Int? = nil) {
        let i = index ?? selected
        guard results.indices.contains(i) else { return }
        let action = results[i]
        dismiss()
        action.run()
    }

    public func controlTextDidChange(_ obj: Notification) { filter(field.stringValue) }
    public func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
        surface.handle(command, in: textView, move: move, choose: { execute() }, dismiss: dismiss)
    }

    public override func layout() {
        super.layout()
        let inset = list.style.inset
        let fieldHeight = ceil(field.intrinsicContentSize.height)
        let width = min(400, max(1, bounds.width - 28))
        let top = fieldHeight + 2 * inset
        // Keep the field stationary while filtering. Allocate only complete
        // rows, including when the host is a short Pixelbook preview.
        let full = top + CGFloat(Self.visibleRows) * Self.rowHeight + inset
        let y = max(12, min(bounds.height * 0.19, bounds.height - full - 12)).rounded()
        let room = max(0, bounds.height - y - top - inset - 12)
        let capacity = min(Self.visibleRows, Int(room / Self.rowHeight))
        let height = results.isEmpty ? min(room, 52) : CGFloat(min(capacity, results.count)) * Self.rowHeight
        panel.place((bounds.width - width) / 2, y, width, height + top + inset)
        surface.layout(headerHeight: top)
        field.place(inset, inset, width - 2 * inset, fieldHeight)
        noResults.place(inset, top + height / 2 - 11, width - 2 * inset, 22)
        if list.frame.height != height + inset { cancelAlignment() }
        list.place(0, top, width, height + inset)
    }
}
