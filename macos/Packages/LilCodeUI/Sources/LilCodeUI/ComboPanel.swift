import AppKit

/// The same searchable contents can be embedded in a preview or hosted in
/// ComboBox's transient popover. AppKit supplies the surrounding material.
public final class ComboPanel: Surface, NSSearchFieldDelegate {
    enum Row: Hashable {
        case heading(String)
        case option(String)
    }

    public var onSelect: (String) -> Void = { _ in }
    public var onDismiss: () -> Void = {}
    public var query: String {
        get { field.stringValue }
        set {
            field.stringValue = newValue
            filter()
        }
    }

    let field = NSSearchField()
    let list = NavigationList<Row>("Options", style: .menu)
    private let divider = NSBox()
    private let empty = label("No results", NSFont.systemFontSize, .secondaryLabelColor)
    private var options = [ComboOption]()
    private var selected: String?
    private var matches = [ComboOption]()
    private var index = 0
    private static let header: CGFloat = 40
    private static let rowHeight: CGFloat = 35
    private static let headingHeight: CGFloat = 28

    public init(placeholder: String) {
        super.init()
        field.isBordered = false
        field.isBezeled = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.cell?.focusRingType = .none
        field.placeholderString = placeholder
        field.sendsSearchStringImmediately = true
        field.delegate = self
        field.setAccessibilityLabel(placeholder)
        field.setAccessibilityLinkedUIElements([list])
        if let cell = field.cell as? NSSearchFieldCell {
            cell.searchButtonCell = nil
            cell.cancelButtonCell = nil
        }
        divider.boxType = .separator
        empty.alignment = .center
        list.onHighlight = { [weak self] row in
            guard let self, case .option(let id) = row,
                let match = matches.firstIndex(where: { $0.id == id })
            else { return }
            index = match
            announce(matches[match])
        }
        list.onSelect = { [weak self] row, _ in
            if case .option(let id) = row { self?.onSelect(id) }
        }
        add(field, divider, list, empty)
        filter()
    }
    public required init?(coder: NSCoder) { nil }

    public func update(_ options: [ComboOption], selected: String?) {
        guard options != self.options || selected != self.selected else { return }
        let current = matches.indices.contains(index) ? matches[index].id : nil
        self.options = options
        self.selected = selected
        invalidateIntrinsicContentSize()
        filter(preferred: query.isEmpty ? selected : current)
    }

    func reset() {
        query = ""
    }

    public func focusSearch() {
        layoutSubtreeIfNeeded()
        if let id = list.selectedID { list.reveal(id) }
        if field.currentEditor() == nil { window?.makeFirstResponder(field) }
    }

    private func filter(preferred: String? = nil) {
        let terms = query.split(whereSeparator: \.isWhitespace).map(String.init)
        matches = options.filter { option in
            if terms.isEmpty { return true }
            let text = [option.title, option.detail, option.section, option.keywords].joined(separator: " ")
            return terms.allSatisfy { text.localizedStandardContains($0) }
        }
        let target = preferred ?? (terms.isEmpty ? selected : nil)
        index = matches.firstIndex { $0.id == target } ?? 0
        empty.isHidden = !matches.isEmpty
        list.isHidden = matches.isEmpty
        var rows = [NavigationItem<Row>]()
        var section = ""
        for option in matches {
            if section != option.section && !option.section.isEmpty {
                rows.append(
                    NavigationItem(.heading(option.id), option.section, role: .heading, height: Self.headingHeight)
                )
            }
            section = option.section
            var row = NavigationItem<Row>(
                .option(option.id), option.title, symbol: option.symbol, height: Self.rowHeight)
            row.detail = option.detail
            row.symbolColor = .labelColor
            let checked = selected == option.id
            row.trailingSymbol = checked ? "checkmark" : ""
            row.accessibilityLabel = [option.title, option.detail, checked ? "Current value" : ""]
                .filter { !$0.isEmpty }.joined(separator: ", ")
            rows.append(row)
        }
        highlight(rows)
    }

    private func highlight(_ rows: [NavigationItem<Row>]) {
        let option = matches.indices.contains(index) ? matches[index] : nil
        let id = option.map { Row.option($0.id) }
        let roomForHeading = list.contentSize.height >= Self.headingHeight + Self.rowHeight + list.bottomPadding
        list.apply(rows, selected: id, reveal: index == 0 && roomForHeading ? rows.first?.id : id, animated: false)
        announce(option)
    }

    private func announce(_ option: ComboOption?) {
        field.setAccessibilityHelp(option?.title ?? empty.stringValue)
        NSAccessibility.post(element: list, notification: .selectedChildrenChanged)
    }

    private func move(_ amount: Int) {
        guard !matches.isEmpty else { return }
        index = (index + amount + matches.count) % matches.count
        highlight(list.items)
    }

    public func controlTextDidChange(_ obj: Notification) { filter() }
    public func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
        guard !textView.hasMarkedText() else { return false }
        switch command {
        case #selector(NSResponder.moveUp(_:)): move(-1)
        case #selector(NSResponder.moveDown(_:)): move(1)
        case #selector(NSResponder.insertNewline(_:)):
            if matches.indices.contains(index) { onSelect(matches[index].id) }
        case #selector(NSResponder.cancelOperation(_:)): onDismiss()
        default: return false
        }
        return true
    }

    // Keep the search field stationary while filtering, including when
    // AppKit has had to place the popover above the button.
    public override var intrinsicContentSize: NSSize {
        var height = Self.header + 12 + Self.rowHeight * CGFloat(max(1, options.count))
        var section = ""
        for option in options {
            if section != option.section && !option.section.isEmpty { height += Self.headingHeight }
            section = option.section
        }
        return NSSize(width: 320, height: min(360, height))
    }

    func sizeFitting(_ available: NSSize) -> NSSize {
        let size = intrinsicContentSize
        return NSSize(
            width: min(size.width, max(160, available.width - 16)),
            height: min(size.height, max(Self.header + 12 + Self.rowHeight, available.height - 16)))
    }

    public override func layout() {
        super.layout()
        let height = ceil(field.fittingSize.height)
        field.place(14, (Self.header - height) / 2, bounds.width - 28, height)
        divider.place(0, Self.header, bounds.width, 1)
        let top = Self.header + list.style.inset
        list.place(0, top, bounds.width, bounds.height - top)
        empty.place(12, list.frame.midY - 9, bounds.width - 24, 18)
    }
}
