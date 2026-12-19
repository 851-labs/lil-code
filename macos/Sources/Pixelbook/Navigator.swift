import AppKit
import LilCodeClient
import LilCodeUI

final class Navigator: MaterialPane, NSSearchFieldDelegate {
    let list = NavigationList<String>("Components")
    let search = NSSearchField()
    private let header = Surface()
    private let empty = Chrome.label("No matching components", 13, color: .secondaryLabelColor)
    private(set) var sections = Catalog.sections
    private var collapsed = Set<String>()
    private var collapsedResults = Set<String>()
    private(set) var current = ""
    var onChoose: (ComponentStory) -> Void = { _ in }

    init() {
        super.init()
        search.setAccessibilityLabel("Search components")
        search.sendsSearchStringImmediately = true
        search.controlSize = .large
        search.placeholderString = "Search"
        search.delegate = self
        search.toolTip = Shortcut.find.help("Find a component")
        list.onSelect = { [weak self] id, _ in
            guard let self, let story = Catalog.path(id, nodes: sections).last?.story else {
                return
            }
            onChoose(story)
        }
        list.onDisclosure = { [weak self] in self?.toggle($0) }
        empty.alignment = .center
        content.add(list, empty)
        header.addSubview(search)
        setSidebarHeader(header, height: search.fittingSize.height + 17)
        filter("")
    }
    required init?(coder: NSCoder) { nil }

    override func layout() {
        super.layout()
        let w = bounds.width
        let fieldHeight = search.fittingSize.height
        search.place(10, 9, w - 20, fieldHeight)
        let top = ToolbarLayout(in: window).height + search.frame.maxY + 8
        layoutSidebar(list, below: top)
        empty.place(10, top + 24, w - 20, 24)
    }

    func focusSearch() {
        window?.makeFirstResponder(search)
        search.selectText(nil)
    }

    private var folded: Set<String> {
        get { search.stringValue.isEmpty ? collapsed : collapsedResults }
        set {
            if search.stringValue.isEmpty { collapsed = newValue } else { collapsedResults = newValue }
        }
    }

    private func toggle(_ id: String) {
        if !folded.insert(id).inserted { folded.remove(id) }
        reload()
    }

    func select(_ id: String, reveal: Bool = true) {
        current = id
        var path = Catalog.path(id, nodes: sections)
        if path.isEmpty && reveal {
            filter("")
            path = Catalog.path(id, nodes: sections)
        }
        if reveal {
            for part in path.dropLast() { folded.remove(part.id) }
        }
        reload(reveal: reveal ? id : nil)
    }

    func filter(_ text: String) {
        if search.stringValue != text { search.stringValue = text }
        collapsedResults.removeAll()
        sections = Catalog.matching(text)
        empty.isHidden = !sections.isEmpty
        list.isHidden = sections.isEmpty
        reload(animated: false)
        if !text.isEmpty { list.contentView.scroll(to: .zero) }
    }

    private func reload(reveal: String? = nil, animated: Bool = true) {
        var items = [NavigationItem<String>]()
        func append(_ node: CatalogItem, parent: String?, depth: Int) {
            let isHeading = node.story == nil
            var item = NavigationItem(
                node.id, node.title, symbol: node.story?.symbol ?? "",
                role: isHeading ? .heading : .item, height: isHeading ? 32 : 27)
            item.parent = parent
            // Reserve a separate disclosure target for selectable parents.
            if !isHeading { item.indentation = CGFloat(depth) * 13 }
            if !node.children.isEmpty { item.expanded = !folded.contains(node.id) }
            items.append(item)
            if item.expanded == true {
                for child in node.children { append(child, parent: node.id, depth: depth + 1) }
            }
        }
        for section in sections { append(section, parent: nil, depth: 0) }
        list.apply(items, selected: current, reveal: reveal, animated: animated)
    }

    func controlTextDidChange(_ obj: Notification) { filter(search.stringValue) }
    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        guard !textView.hasMarkedText() else { return false }
        if selector == #selector(NSResponder.cancelOperation(_:)) {
            filter("")
            window?.makeFirstResponder(list)
            select(current)
            return true
        }
        if selector == #selector(NSResponder.insertNewline(_:)) || selector == #selector(NSResponder.moveDown(_:))
        {
            guard let story = firstResult else { return true }
            window?.makeFirstResponder(list)
            onChoose(story)
            return true
        }
        return false
    }

    func matchingSection(in story: ComponentStory) -> Int {
        let path = Catalog.path(story.id).map(\.title)
        let common = (path + [story.id] + story.keywords).joined(separator: " ")
        let terms = search.stringValue.split(whereSeparator: \.isWhitespace)
            .filter { !common.localizedCaseInsensitiveContains(String($0)) }
        guard !terms.isEmpty else { return 0 }
        return story.variants.firstIndex { name in
            terms.allSatisfy { name.localizedCaseInsensitiveContains(String($0)) }
        } ?? 0
    }

    var firstResult: ComponentStory? {
        let choices = sections.flatMap(\.leaves)
        let terms = search.stringValue.split(whereSeparator: \.isWhitespace)
        if let last = terms.last, let exact = choices.first(where: { $0.id == last.lowercased() }) {
            return exact
        }
        // An ancestor can be visible solely to provide context for a matching child.
        // Pressing Return should open the matching story, including for variant searches.
        return choices.first { story in
            let names = Catalog.path(story.id, nodes: sections).map(\.title)
            let text = (names + [story.id] + story.variants + story.keywords).joined(separator: " ")
            return terms.allSatisfy { text.localizedCaseInsensitiveContains(String($0)) }
        } ?? choices.first
    }
}
