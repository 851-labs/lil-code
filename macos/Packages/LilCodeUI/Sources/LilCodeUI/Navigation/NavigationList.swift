import AppKit

private final class ListDocument: Surface {
    var backgroundMenu: () -> NSMenu? = { nil }
    override func menu(for event: NSEvent) -> NSMenu? { backgroundMenu() }
}

/// Accessibility can address a row before it has a view. Mount it only
/// when the user navigates there, keeping the scrolling viewport bounded.
private final class OffscreenEntry: NSAccessibilityElement {
    var focus: () -> Void = {}
    var press: () -> Bool = { false }

    override func setAccessibilityFocused(_ focused: Bool) {
        if focused { focus() }
        super.setAccessibilityFocused(focused)
    }
    override func accessibilityPerformPress() -> Bool { press() }
}

/// A compact list for flat results and hierarchical navigation. The owner
/// supplies visible items in display order and keeps expansion state.
public final class NavigationList<ID: Hashable>: NSScrollView, FrameReceiver {
    public typealias Item = NavigationItem<ID>
    public enum Input { case pointer, keyboard }
    public enum Style {
        case sidebar, menu
        var inset: CGFloat { self == .menu ? 6 : 10 }
    }
    public let style: Style
    /// Pointing at a menu row moves the keyboard highlight without committing it.
    public var onHighlight: (ID) -> Void = { _ in }
    public var onSelect: (ID, Input) -> Void = { _, _ in }
    public var onDisclosure: (ID) -> Void = { _ in }
    public var onAction: (ID, Int) -> Void = { _, _ in }
    /// A transient lock should affect mounted controls without changing the
    /// identity, layout or accessibility order of the entire document.
    public var rowActionsEnabled = true {
        didSet {
            guard oldValue != rowActionsEnabled else { return }
            for row in mounted.values { row.actionsEnabled = rowActionsEnabled }
        }
    }
    public var menuForItem: (ID?) -> NSMenu? = { _ in nil }
    /// Only the main hit area of a selectable row can start a drag.
    public var onDrag: ((ID, NSEvent) -> Void)? {
        didSet {
            for (id, index) in positions.index {
                if let row = row(for: id) { bindDrag(row, item: positions.slots[index].item) }
            }
        }
    }
    public var allowsKeyboardFocus = true
    public var navigatesHeadings = false
    public var animationsEnabled = true {
        didSet { if !animationsEnabled { finish() } }
    }
    public private(set) var items: [Item] = []
    // Folding a folder hides the selection without changing which child
    // the owner selected. Keep keyboard focus on the folder as it reopens.
    private var selection: ID?
    public var selectedID: ID? { selection.flatMap { positions.index[$0] == nil ? nil : $0 } }
    public override var acceptsFirstResponder: Bool { allowsKeyboardFocus }

    // NSScrollView normally redirects focus to the document. This scroll
    // view handles navigation, while its document only positions rows.
    public override func becomeFirstResponder() -> Bool { allowsKeyboardFocus }

    public override func resignFirstResponder() -> Bool {
        if focusGroup != nil {
            focusGroup = nil
            displayRows(progress: nil, animated: false)
        }
        return true
    }

    private let document = ListDocument()
    private var positions = NavigationLayout<ID>()
    private var mounted: [Int: NavigationRow<ID>] = [:]
    // Keep a bounded supply of empty controls across scrolling and regrouping.
    // Menu rows stay attached while hidden. Sidebar rows leave the document.
    private var spareRows = [NavigationRow<ID>]()
    private var offscreenEntries = [ID: OffscreenEntry]()
    private let clock = FrameClock()
    private var start: CFTimeInterval?
    private var scrollMotion: (from: CGFloat, to: CGFloat)?
    private var pendingReveal: ID?
    private var viewportHeight: CGFloat = 0
    private var drawing = false
    private var focusGroup: ID?
    private var prefix = ""
    private var lastKey: TimeInterval = 0

    // Keep the last item clear of the rounded corners. This space scrolls
    // with the document so there is no clipping strip above the panel edge.
    var bottomPadding: CGFloat { style.inset }
    var bottomCornerRadius: CGFloat = 0 {
        didSet { if bottomCornerRadius != oldValue { needsLayout = true } }
    }

    // Rows scroll behind the title bar. Keep layout positions relative to the
    // first row so keyboard paging and accessibility exclude covered rows.
    public var topPadding: CGFloat = 0 {
        didSet {
            if topPadding != oldValue {
                scrollerInsets.top = topPadding
                needsLayout = true
            }
        }
    }
    private var viewport: CGRect {
        var rect = documentVisibleRect
        rect.size.height = max(0, rect.height - topPadding)
        return rect
    }

    public override func hitTest(_ point: NSPoint) -> NSView? {
        let local = convert(point, from: superview)
        if topPadding > 0, (isFlipped ? local.y : bounds.maxY - local.y) < topPadding { return nil }
        return super.hitTest(point)
    }

    public init(_ name: String, style: Style = .sidebar) {
        self.style = style
        super.init(frame: .zero)
        if style == .menu {
            allowsKeyboardFocus = false
            animationsEnabled = false
            horizontalScrollElasticity = .none
        }
        drawsBackground = false
        hasVerticalScroller = true
        autohidesScrollers = true
        scrollerStyle = .overlay
        automaticallyAdjustsContentInsets = false
        documentView = document
        document.backgroundMenu = { [weak self] in self?.menuForItem(nil) }
        setAccessibilityLabel(name)
        setAccessibilityRole(.list)
        setAccessibilityElement(true)
    }
    public required init?(coder: NSCoder) { nil }

    public func apply(_ entries: [Item], selected: ID?, reveal: ID? = nil, animated: Bool = true) {
        let shouldAnimate =
            animated && animationsEnabled && !items.isEmpty && !entries.isEmpty
            && contentSize.height > 0 && FrameClock.canAnimate(self)
        update(
            entries, selected: selected, reveal: reveal, at: shouldAnimate ? CACurrentMediaTime() : nil,
            framesPerSecond: shouldAnimate ? window?.screen?.maximumFramesPerSecond ?? 60 : 0)
        if start != nil { clock.start(in: self, receiver: self) }
    }

    // Separating the timeline from the display link also lets tests exercise
    // actual AppKit rows under a deterministic clock in a hidden window.
    func update(_ entries: [Item], selected: ID?, reveal: ID?, at time: CFTimeInterval?, framesPerSecond: Int = 0)
    {
        let changed = items != entries
        let animated = time != nil
        if selection != selected { focusGroup = nil }
        if changed {
            let anchor = positions.slots[positions.visible(viewport)].first { !$0.retiring }
            items = entries
            positions.set(entries, animated: animated, viewport: viewport)
            if !offscreenEntries.isEmpty {
                offscreenEntries = offscreenEntries.filter { positions.index[$0.key] != nil }
            }
            start = animated && positions.slots.contains(where: { $0.current != $0.target }) ? time : nil
            if start == nil { clock.stop() }
            scrollMotion = nil
            if start != nil, contentView.bounds.minY > 0, let anchor,
                let next = positions.index[anchor.item.id], positions.slots[next].key == anchor.key
            {
                let delta = targetOrigin(next) - anchor.origin
                if delta != 0 {
                    scrollMotion = (contentView.bounds.minY, contentView.bounds.minY + delta)
                }
            }
        }
        selection = selected
        if let focusGroup, positions.index[focusGroup] == nil { self.focusGroup = nil }
        if !animated && start != nil { finish() }
        if let reveal { requestReveal(reveal) }
        if changed, let time, start != nil, framesPerSecond > 0 {
            // Put the first slice of the fold in the click transaction. The
            // display link takes over from this position on the next frame.
            start = time - 1 / Double(max(60, framesPerSecond))
            advance(to: time, reduceMotion: false)
        } else {
            displayRows(progress: start == nil ? 1 : nil, animated: animated)
        }
    }

    private func targetOrigin(_ index: Int) -> CGFloat {
        positions.slots[..<index].reduce(0) { $0 + $1.target.height }
    }

    public func row(for id: ID) -> NavigationRow<ID>? {
        guard let index = positions.index[id] else { return nil }
        return mounted[positions.slots[index].key]
    }

    public func rect(for id: ID) -> CGRect? {
        guard let index = positions.index[id] else { return nil }
        return frame(for: positions.slots[index])
    }

    public func reveal(_ id: ID) {
        requestReveal(id)
        displayRows(progress: start == nil ? 1 : nil, animated: false)
    }

    private func requestReveal(_ id: ID) {
        guard let index = positions.index[id] else { return }
        guard contentSize.height > topPadding else {
            pendingReveal = id
            return
        }
        pendingReveal = nil
        let top = targetOrigin(index)
        let bottom = top + positions.slots[index].target.height + bottomPadding
        let from = contentView.bounds.minY
        let viewport = contentSize.height - topPadding
        let desired = scrollMotion?.to ?? from
        let to = min(top, max(desired, bottom - viewport))
        scrollMotion = to == from ? nil : (from, to)
    }

    private func frame(for slot: NavigationLayout<ID>.Slot) -> CGRect {
        let scale = window?.backingScaleFactor ?? 1
        let y = (slot.origin * scale).rounded() / scale
        let end = (slot.bottom * scale).rounded() / scale
        return CGRect(x: 0, y: y + topPadding, width: contentSize.width, height: end - y)
    }

    func advance(to time: CFTimeInterval, reduceMotion: Bool) {
        guard let start else { return }
        let progress = FrameClock.easeOut((time - start) / 0.215)
        if progress >= 1 || reduceMotion || inLiveResize {
            finish()
            return
        }
        positions.advance(progress)
        displayRows(progress: progress, animated: true)
    }

    public func finish() {
        clock.stop()
        guard start != nil else { return }
        start = nil
        positions.advance(1)
        displayRows(progress: 1, animated: false)
    }

    public override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil { finish() }
        super.viewWillMove(toWindow: newWindow)
    }

    public override func layout() {
        super.layout()
        if inLiveResize { finish() }
        if let pendingReveal {
            requestReveal(pendingReveal)
        } else if style == .menu, viewportHeight != contentSize.height, let selectedID {
            requestReveal(selectedID)
        }
        viewportHeight = contentSize.height
        displayRows(progress: start == nil ? 1 : nil, animated: false)
    }

    public override func reflectScrolledClipView(_ clip: NSClipView) {
        super.reflectScrolledClipView(clip)
        guard !drawing, clip === contentView else { return }
        displayRows(progress: nil, animated: false)
    }

    public override func scrollWheel(with event: NSEvent) {
        scrollMotion = nil
        if !forwardScrollIfContentFits(event) { super.scrollWheel(with: event) }
    }

    private func displayRows(progress: CGFloat?, animated: Bool) {
        guard !drawing, contentSize.width > 0, contentSize.height > 0 else { return }
        drawing = true
        defer { drawing = false }
        let size = CGSize(
            width: contentSize.width,
            height: max(contentSize.height, topPadding + ceil(positions.height) + bottomPadding))
        if style == .menu {
            let elasticity: NSScrollView.Elasticity = size.height > contentSize.height ? .automatic : .none
            if verticalScrollElasticity != elasticity { verticalScrollElasticity = elasticity }
        }
        if document.frame.size != size { document.setFrameSize(size) }
        if let progress, let scrollMotion {
            let y = scrollMotion.from + (scrollMotion.to - scrollMotion.from) * progress
            contentView.scroll(to: CGPoint(x: 0, y: max(0, min(y, size.height - contentSize.height))))
            // Direct clip-view scrolling does not update the native thumb.
            super.reflectScrolledClipView(contentView)
            if progress >= 1 { self.scrollMotion = nil }
        }
        let range = positions.visible(documentVisibleRect.offsetBy(dx: 0, dy: -topPadding).insetBy(dx: 0, dy: -60))
        var unused = Set(mounted.keys)
        let active = focusGroup ?? selectedID
        for index in range {
            let slot = positions.slots[index]
            guard slot.current.height > 0 else { continue }
            let key = slot.key
            let row: NavigationRow<ID>
            if let existing = mounted[key] {
                row = existing
            } else {
                row = makeRow(slot.item)
                mounted[key] = row
                if row.superview == nil { document.addSubview(row) }
            }
            unused.remove(key)
            let rect = frame(for: slot)
            if row.frame != rect { row.frame = rect }
            // Filtering may leave space below the last result. Only round
            // the row that actually meets the bottom of the menu.
            if style == .menu {
                row.bottomCornerRadius = rect.maxY + bottomPadding == size.height ? bottomCornerRadius : 0
            }
            row.display(slot, selected: slot.item.id == active, animated: animated)
            if row.isHidden { row.isHidden = false }
        }
        // Finish binding this frame before retiring its old hit targets.
        for key in unused {
            guard let row = mounted.removeValue(forKey: key) else { continue }
            let recycle = row.canRecycle && spareRows.count < (style == .menu ? 14 : 32)
            if style == .menu && recycle {
                row.isHidden = true
            } else {
                row.removeFromSuperview()
            }
            row.park()
            if recycle { spareRows.append(row) }
        }
    }

    private func makeRow(_ item: Item) -> NavigationRow<ID> {
        let row = spareRows.popLast() ?? NavigationRow(item, style: style)
        let id = item.id
        if style == .menu {
            row.pointed = { [weak self] in
                guard let self, selectedID != id, positions.index[id] != nil else { return }
                selection = id
                displayRows(progress: nil, animated: false)
                onHighlight(id)
            }
        }
        row.invoke = { [weak self] in self?.activate(id) }
        row.expand = { [weak self] in self?.disclose(id) }
        row.actionsEnabled = rowActionsEnabled
        row.action = { [weak self] index in
            guard let self, rowActionsEnabled else { return }
            onAction(id, index)
        }
        row.contextMenu = { [weak self] in self?.menuForItem(id) }
        if onDrag != nil { bindDrag(row, item: item) }
        return row
    }

    private func bindDrag(_ row: NavigationRow<ID>, item: Item) {
        guard item.role == .item, onDrag != nil else {
            row.beginDrag = nil
            return
        }
        row.beginDrag = { [weak self, id = item.id] event in
            guard let self, positions.index[id] != nil else { return }
            onDrag?(id, event)
        }
    }

    public func activate(_ id: ID, via input: Input = .pointer) {
        guard let index = positions.index[id] else { return }
        if positions.slots[index].item.role != .item {
            disclose(id)
            return
        }
        if allowsKeyboardFocus && window?.firstResponder !== self { window?.makeFirstResponder(self) }
        focusGroup = nil
        selection = id
        if input == .keyboard { requestReveal(id) }
        displayRows(progress: start == nil ? 1 : nil, animated: animationsEnabled && FrameClock.canAnimate(self))
        onSelect(id, input)
        NSAccessibility.post(element: self, notification: .selectedChildrenChanged)
    }

    public func disclose(_ id: ID) {
        guard let index = positions.index[id], positions.slots[index].item.expanded != nil else { return }
        onDisclosure(id)
    }

    // The subview order is creation order. Accessibility should follow the
    // items instead, especially after a pin, reorder or mid-flight reversal.
    public override func accessibilityChildren() -> [Any]? {
        items.enumerated().map { index, item -> Any in
            if let row = row(for: item.id) { return row }
            let id = item.id
            let entry = offscreenEntries[id] ?? OffscreenEntry()
            offscreenEntries[id] = entry
            entry.setAccessibilityParent(self)
            entry.setAccessibilityRole(item.role == .heading && item.expanded == nil ? .staticText : .row)
            entry.setAccessibilityIndex(index)
            entry.setAccessibilityLabel(item.accessibilityLabel ?? item.title)
            entry.setAccessibilitySelected(id == (focusGroup ?? selectedID))
            if let expanded = item.expanded { entry.setAccessibilityExpanded(expanded) }
            if let frame = rect(for: id) {
                entry.setAccessibilityFrameInParentSpace(document.convert(frame, to: self))
            }
            entry.focus = { [weak self] in self?.reveal(id) }
            entry.press = { [weak self] in
                guard let self, positions.index[id] != nil else { return false }
                finish()
                reveal(id)
                return row(for: id)?.accessibilityPerformPress() ?? false
            }
            return entry
        }
    }

    public override func accessibilityVisibleChildren() -> [Any]? {
        positions.slots[positions.visible(viewport)].compactMap { slot in
            !slot.retiring && slot.current.height > 0 ? mounted[slot.key] : nil
        }
    }

    public override func accessibilitySelectedChildren() -> [Any]? {
        guard let id = focusGroup ?? selectedID else { return [] }
        if let view = row(for: id) { return [view] }
        guard let index = items.firstIndex(where: { $0.id == id }), let rows = accessibilityChildren() else {
            return []
        }
        return [rows[index]]
    }

    private func focusContainer(_ id: ID) {
        focusGroup = id
        reveal(id)
        NSAccessibility.post(element: self, notification: .selectedChildrenChanged)
    }

    private func moveFocus(to item: Item) {
        if item.role == .item {
            activate(item.id, via: .keyboard)
        } else {
            focusContainer(item.id)
        }
    }

    public override func accessibilityPerformShowMenu() -> Bool {
        if let id = focusGroup ?? selectedID {
            reveal(id)
            return row(for: id)?.accessibilityPerformShowMenu() ?? false
        }
        guard let menu = menuForItem(nil) else { return false }
        return menu.popUp(positioning: nil, at: .init(x: bounds.midX, y: bounds.midY), in: self)
    }

    public override func keyDown(with event: NSEvent) {
        if allowsKeyboardFocus, event.keyCode == 109, event.modifierFlags.contains(.shift),
            accessibilityPerformShowMenu()
        {
            return
        }
        guard allowsKeyboardFocus, event.modifierFlags.intersection([.command, .control, .option]).isEmpty
        else {
            super.keyDown(with: event)
            return
        }
        let current = items.firstIndex { $0.id == (focusGroup ?? selectedID) }
        switch event.keyCode {
        case 125, 126, 115, 119, 116, 121:
            let forward = [125, 115, 121].contains(event.keyCode)
            let step = forward ? 1 : -1
            var index = (current ?? (forward ? -1 : items.count)) + step
            if event.keyCode == 115 { index = 0 }
            if event.keyCode == 119 { index = items.count - 1 }
            let page = event.keyCode == 116 || event.keyCode == 121
            var distance: CGFloat = 0
            var candidate: Item?
            while items.indices.contains(index) {
                let item = items[index]
                distance += item.height
                if item.role != .heading || (navigatesHeadings && item.expanded != nil) {
                    candidate = item
                    if !page || distance >= contentSize.height - topPadding { break }
                }
                index += step
            }
            if let candidate { moveFocus(to: candidate) }
        case 123, 124:
            guard let current else { return }
            let item = items[current]
            let right = event.keyCode == 124
            if item.expanded == !right {
                disclose(item.id)
            } else if !right, let parent = item.parent, positions.index[parent] != nil {
                focusContainer(parent)
            } else if right, let child = items.first(where: { $0.parent == item.id }) {
                moveFocus(to: child)
            }
        case 36, 49, 76:
            if let current { activate(items[current].id, via: .keyboard) }
        default:
            guard let text = event.characters, text.first?.isLetter == true || text.first?.isNumber == true
            else {
                super.keyDown(with: event)
                return
            }
            prefix = (event.timestamp - lastKey > 0.7 ? "" : prefix) + text.lowercased()
            lastKey = event.timestamp
            if let hit = items.first(where: { $0.role == .item && $0.title.lowercased().hasPrefix(prefix) }) {
                activate(hit.id, via: .keyboard)
            }
        }
    }
}
