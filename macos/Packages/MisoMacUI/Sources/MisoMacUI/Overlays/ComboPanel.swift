import AppKit

/// The live picker and the embedded Pixelbook examples share this menu surface.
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

    let surface = SearchSurface()
    var field: NSSearchField { surface.field }
    let list = NavigationList<Row>("Options", style: .menu)
    private let empty = label("No results", NSFont.systemFontSize, .secondaryLabelColor)
    private var options = [ComboOption]()
    private var selected: String?
    private var matches = [ComboOption]()
    private var index = 0
    private var menuSize: NSSize?
    private let maximumWidth: CGFloat
    private static let rowHeight: CGFloat = 28
    private static let visibleRows = 10
    private var header: CGFloat { ceil(field.intrinsicContentSize.height) + 2 * list.style.inset }

    public init(placeholder: String, maximumWidth: CGFloat = 300) {
        self.maximumWidth = maximumWidth
        super.init()
        addSubview(surface.panel)
        surface.setUpSearch(placeholder: placeholder, label: placeholder, results: list, delegate: self)
        list.verticalLineScroll = Self.rowHeight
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
        surface.contents.add(field, list, empty)
        filter()
    }
    public required init?(coder: NSCoder) { nil }

    public func update(_ options: [ComboOption], selected: String?) {
        let changed = options != self.options
        guard changed || selected != self.selected else { return }
        let current = matches.indices.contains(index) ? matches[index].id : nil
        if changed {
            self.options = options
            menuSize = nil
            invalidateIntrinsicContentSize()
        }
        self.selected = selected
        filter(preferred: query.isEmpty ? selected : current)
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // An embedded panel retains its search. Reset a dismissed menu only
        // once it is offscreen, so the fade never shows a different result.
        if window == nil, superview is Popper, !query.isEmpty {
            reset()
            layoutSubtreeIfNeeded()
        }
    }

    /// Changing menu levels also clears the search. Rebuild the rows
    /// once, without applying the old filter to the new set of options.
    func open(_ options: [ComboOption], selected: String?) {
        if self.options == options && self.selected == selected {
            reset()
            return
        }
        if !query.isEmpty { field.stringValue = "" }
        update(options, selected: selected)
    }

    func reset() {
        guard query.isEmpty else {
            query = ""
            return
        }
        let next = matches.firstIndex { $0.id == selected } ?? 0
        guard index != next else { return }
        index = next
        highlight(list.items)
    }

    public func focusSearch() {
        layoutSubtreeIfNeeded()
        if let id = list.selectedID { list.reveal(id) }
        if field.currentEditor() == nil { window?.makeFirstResponder(field) }
    }

    private func filter(preferred: String? = nil) {
        let terms = query.split(whereSeparator: \.isWhitespace).map(String.init)
        matches =
            terms.isEmpty
            ? options
            : options.filter { option in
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
                    NavigationItem(.heading(option.id), option.section, role: .heading, height: Self.rowHeight)
                )
            }
            section = option.section
            var row = NavigationItem<Row>(
                .option(option.id), option.title, symbol: option.symbol, height: Self.rowHeight)
            row.detail = option.detail
            row.truncatesMiddle = true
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
        let roomForHeading = list.contentSize.height >= 2 * Self.rowHeight + list.bottomPadding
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
        surface.handle(
            command, in: textView, move: move,
            choose: { if matches.indices.contains(index) { onSelect(matches[index].id) } },
            dismiss: onDismiss)
    }

    // Size from the complete menu. Filtering and moving the checkmark must
    // never move the editor, even when the menu opens above the button.
    public override var intrinsicContentSize: NSSize {
        if let menuSize { return menuSize }
        let normal = NSFont.systemFont(ofSize: NSFont.systemFontSize)
        let small = NSFont.systemFont(ofSize: NSFont.smallSystemFontSize)
        func width(_ text: String, _ font: NSFont) -> CGFloat {
            ceil((text as NSString).size(withAttributes: [.font: font]).width)
        }
        let margins = 2 * (list.style.inset + 10)
        var span = max(194, width(field.placeholderString ?? "", normal) + 58)
        var count = options.count
        var section = ""
        for option in options {
            if section != option.section && !option.section.isEmpty {
                count += 1
                span = max(span, margins + 8 + width(option.section, small))
            }
            section = option.section
            if span >= maximumWidth {
                if count >= Self.visibleRows { break }
                continue
            }
            // Match NavigationRow's symbol, optional detail and checkmark slots.
            let icon: CGFloat = option.symbol.isEmpty ? 0 : 25
            let detail = option.detail.isEmpty ? 0 : width(option.detail, small) + 11
            span = max(span, margins + icon + width(option.title, normal) + 4 + detail + 23)
        }
        let rows = CGFloat(max(1, min(Self.visibleRows, count)))
        let size = NSSize(
            width: min(maximumWidth, span), height: header + rows * Self.rowHeight + list.bottomPadding)
        menuSize = size
        return size
    }

    // Popper has already reserved the gap and window insets.
    func sizeFitting(_ available: NSSize) -> NSSize {
        let size = intrinsicContentSize
        let fixed = header + list.bottomPadding
        let rows = floor((available.height - fixed) / Self.rowHeight)
        guard rows >= 1 else { return .zero }
        return NSSize(
            width: min(size.width, available.width),
            height: min(size.height, fixed + rows * Self.rowHeight))
    }

    public override func layout() {
        super.layout()
        let inset = list.style.inset
        let top = header
        surface.panel.frame = bounds
        surface.layout(headerHeight: top)
        field.place(inset, inset, bounds.width - 2 * inset, top - 2 * inset)
        // The search field and final option sit the same distance inside the glass.
        list.bottomCornerRadius = field.frame.height / 2
        list.place(0, top, bounds.width, bounds.height - top)
        empty.place(12, list.frame.midY - 9, bounds.width - 24, 18)
    }
}
