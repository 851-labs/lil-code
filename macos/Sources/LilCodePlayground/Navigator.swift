import AppKit
import LilCode
import LilCodeUI

private final class ItemLabel: NSTableCellView {
    init(_ item: CatalogItem) {
        super.init(frame: .zero)
        let name = NSTextField(labelWithString: item.title)
        name.lineBreakMode = .byTruncatingTail
        addSubview(name)
        textField = name
        if let story = item.story {
            let icon = NSImageView()
            icon.image = NSImage(systemSymbolName: story.symbol, accessibilityDescription: nil)
            icon.setAccessibilityElement(false)
            addSubview(icon)
            imageView = icon
        } else {
            name.font = .preferredFont(forTextStyle: .subheadline)
            name.textColor = .secondaryLabelColor
        }
        setAccessibilityLabel(item.title)
    }
    required init?(coder: NSCoder) { nil }

    override func layout() {
        super.layout()
        let size = min(20, bounds.height)
        imageView?.place(0, (bounds.height - size) / 2, size, size)
        let inset: CGFloat = imageView == nil ? 0 : size + 5
        guard let textField else { return }
        let height = textField.fittingSize.height
        textField.place(inset, (bounds.height - height) / 2, bounds.width - inset, height)
    }
}

final class Navigator: Surface, NSOutlineViewDelegate, NSOutlineViewDataSource, NSSearchFieldDelegate {
    let outline = NSOutlineView()
    let search = NSSearchField()
    private let scroll = NSScrollView()
    private let empty = Chrome.label("No matching components", 13, color: .secondaryLabelColor)
    private let column = NSTableColumn(identifier: .init("Component"))
    private(set) var sections = Catalog.sections
    private var changing = false
    private var collapsed = Set<String>()
    private(set) var current = ""
    var onChoose: (ComponentStory) -> Void = { _ in }

    init() {
        super.init()
        search.setAccessibilityLabel("Search components")
        search.sendsSearchStringImmediately = true
        search.placeholderString = "Search components"
        search.delegate = self
        search.toolTip = "Find a component  ⌘F"
        outline.headerView = nil
        outline.addTableColumn(column)
        outline.outlineTableColumn = column
        outline.style = .sourceList
        outline.backgroundColor = .clear
        outline.floatsGroupRows = false
        outline.allowsMultipleSelection = false
        outline.allowsEmptySelection = true
        outline.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
        outline.setAccessibilityLabel("Components")
        outline.dataSource = self
        outline.delegate = self
        outline.target = self
        outline.action = #selector(chooseRow)
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.automaticallyAdjustsContentInsets = false
        scroll.documentView = outline
        empty.alignment = .center
        add(scroll, empty, search)
        filter("")
    }
    required init?(coder: NSCoder) { nil }

    override func layout() {
        super.layout()
        let w = bounds.width
        let fieldHeight = search.fittingSize.height
        search.place(12, 5, w - 24, fieldHeight)
        let top = fieldHeight + 12
        scroll.place(0, top, w, bounds.height - top)
        outline.sizeLastColumnToFit()
        empty.place(10, 69, w - 20, 24)
    }

    func focusSearch() {
        window?.makeFirstResponder(search)
        search.selectText(nil)
    }

    func select(_ id: String, reveal: Bool = true) {
        current = id
        var path = Catalog.path(id, nodes: sections)
        if path.isEmpty && reveal {
            filter("")
            path = Catalog.path(id, nodes: sections)
        }
        changing = true
        defer { changing = false }
        if reveal {
            for part in path.dropLast() {
                outline.expandItem(part)
                if search.stringValue.isEmpty { collapsed.remove(part.id) }
            }
        }
        guard let item = path.last, outline.row(forItem: item) >= 0 else {
            outline.deselectAll(nil)
            return
        }
        let row = outline.row(forItem: item)
        outline.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        if reveal { outline.scrollRowToVisible(row) }
    }

    func filter(_ text: String) {
        if search.stringValue != text { search.stringValue = text }
        changing = true
        sections = Catalog.matching(text)
        empty.isHidden = !sections.isEmpty
        scroll.isHidden = sections.isEmpty
        outline.reloadData()
        for section in sections {
            outline.expandItem(section)
            for item in section.children where !item.children.isEmpty {
                if !text.isEmpty || !collapsed.contains(item.id) {
                    outline.expandItem(item)
                } else {
                    outline.collapseItem(item)
                }
            }
        }
        changing = false
        select(current, reveal: false)
        if !text.isEmpty { scroll.contentView.scroll(to: .zero) }
    }

    func controlTextDidChange(_ obj: Notification) { filter(search.stringValue) }
    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        guard !textView.hasMarkedText() else { return false }
        if selector == #selector(NSResponder.cancelOperation(_:)) {
            filter("")
            window?.makeFirstResponder(outline)
            select(current)
            return true
        }
        if selector == #selector(NSResponder.insertNewline(_:)) || selector == #selector(NSResponder.moveDown(_:))
        {
            guard let story = firstResult else { return true }
            window?.makeFirstResponder(outline)
            onChoose(story)
            return true
        }
        return false
    }

    var firstResult: ComponentStory? {
        let choices = sections.flatMap(\.leaves)
        let terms = search.stringValue.split(whereSeparator: \.isWhitespace)
        // An ancestor can be visible solely to provide context for a matching child.
        // Pressing Return should open the matching story, including for variant searches.
        return choices.first { story in
            let names = Catalog.path(story.id, nodes: sections).map(\.title)
            let text = (names + [story.id] + story.variants).joined(separator: " ")
            return terms.allSatisfy { text.localizedCaseInsensitiveContains(String($0)) }
        } ?? choices.first
    }

    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        (item as? CatalogItem)?.children.count ?? sections.count
    }
    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        ((item as? CatalogItem)?.children ?? sections)[index]
    }
    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
        (item as? CatalogItem)?.children.isEmpty == false
    }
    func outlineView(_ outlineView: NSOutlineView, shouldShowOutlineCellForItem item: Any) -> Bool {
        (item as? CatalogItem)?.story != nil
    }
    func outlineView(_ outlineView: NSOutlineView, shouldSelectItem item: Any) -> Bool {
        (item as? CatalogItem)?.story != nil
    }
    func outlineView(_ outlineView: NSOutlineView, shouldCollapseItem item: Any) -> Bool {
        (item as? CatalogItem)?.story != nil
    }
    func outlineView(_ outlineView: NSOutlineView, isGroupItem item: Any) -> Bool {
        (item as? CatalogItem)?.story == nil
    }
    func outlineView(_ outlineView: NSOutlineView, viewFor tableColumn: NSTableColumn?, item: Any) -> NSView? {
        (item as? CatalogItem).map(ItemLabel.init)
    }

    func outlineViewItemDidCollapse(_ notification: Notification) {
        guard !changing, search.stringValue.isEmpty,
            let item = notification.userInfo?["NSObject"] as? CatalogItem
        else { return }
        collapsed.insert(item.id)
    }
    func outlineViewItemDidExpand(_ notification: Notification) {
        guard !changing, search.stringValue.isEmpty,
            let item = notification.userInfo?["NSObject"] as? CatalogItem
        else { return }
        collapsed.remove(item.id)
    }
    func outlineViewSelectionDidChange(_ notification: Notification) { chooseRow() }

    @objc private func chooseRow() {
        guard !changing, outline.selectedRow >= 0,
            let item = outline.item(atRow: outline.selectedRow) as? CatalogItem,
            let story = item.story, story.id != current
        else { return }
        onChoose(story)
    }
}
