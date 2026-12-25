import AppKit

private final class RowButton: NSButton {
    var invoke: () -> Void = {}
    var beginDrag: ((NSEvent) -> Void)?
    private var pressOrigin: CGPoint?
    private(set) var trackingClick = false
    var pressed: Bool { trackingClick || pressOrigin != nil }

    init(transparent: Bool = false) {
        super.init(frame: .zero)
        title = ""
        isBordered = false
        isTransparent = transparent
        refusesFirstResponder = true
        imagePosition = .imageOnly
        contentTintColor = .secondaryLabelColor
        target = self
        action = #selector(press)
        setAccessibilityElement(false)
    }
    required init?(coder: NSCoder) { nil }
    @objc private func press() { invoke() }
    override func menu(for event: NSEvent) -> NSMenu? { superview?.menu(for: event) }

    // NSButton normally tracks through mouse-up in a nested event loop.
    // Opted-in rows need the original drag event to start an AppKit session.
    override func mouseDown(with event: NSEvent) {
        guard beginDrag != nil, isEnabled else {
            trackingClick = true
            defer { trackingClick = false }
            return super.mouseDown(with: event)
        }
        pressOrigin = event.locationInWindow
    }

    override func mouseDragged(with event: NSEvent) {
        guard beginDrag != nil else { return super.mouseDragged(with: event) }
        guard let press = pressOrigin else { return }
        let point = event.locationInWindow
        guard hypot(point.x - press.x, point.y - press.y) >= 4 else { return }
        pressOrigin = nil
        beginDrag?(event)
    }

    override func mouseUp(with event: NSEvent) {
        guard beginDrag != nil else { return super.mouseUp(with: event) }
        guard pressOrigin != nil else { return }
        pressOrigin = nil
        guard isEnabled, window != nil, visibleRect.contains(convert(event.locationInWindow, from: nil)) else {
            return
        }
        sendAction(action, to: target)
    }
}

/// Live controls move with the row. The main button covers the title and
/// leaves independent hit areas for a branch disclosure and hover actions.
public final class NavigationRow<ID: Hashable>: Surface, HoverTracking {
    typealias Metrics = NavigationLayout<ID>.Metrics

    let highlight = NSView()
    var bottomCornerRadius: CGFloat = 0 {
        didSet { if bottomCornerRadius != oldValue { needsLayout = true } }
    }
    public let icon = NSImageView()
    private let name = label("")
    private let subtitle = label("", NSFont.smallSystemFontSize, .secondaryLabelColor)
    private let detail = label("", NSFont.smallSystemFontSize, .secondaryLabelColor)
    private let trailing = NSImageView()
    private let indicator = NSImageView()
    private let chevron = NSImageView()
    private let primary = RowButton(transparent: true)
    private let disclosure = RowButton(transparent: true)
    private var buttons = [RowButton]()
    private var tracking: NSTrackingArea?
    private var item: NavigationItem<ID>
    private var metrics: Metrics
    private let style: NavigationList<ID>.Style
    private var selected = false
    private var hovered = false
    private var accessibleActions: [NSAccessibilityCustomAction] = []
    private var actionGeneration: UInt64 = 0
    var actionsEnabled = true {
        didSet {
            guard oldValue != actionsEnabled, !item.actions.isEmpty else { return }
            publishActions()
            if hovered { updateControls() }
        }
    }
    private var retiring = false
    private var animate = false
    var invoke: () -> Void = {}
    var pointed: (() -> Void)?
    var expand: () -> Void = {}
    var action: (Int) -> Void = { _ in }
    var contextMenu: () -> NSMenu? = { nil }
    var beginDrag: ((NSEvent) -> Void)? {
        get { primary.beginDrag }
        set { primary.beginDrag = newValue }
    }

    init(_ item: NavigationItem<ID>, style: NavigationList<ID>.Style) {
        self.style = style
        self.item = item
        metrics = Metrics(item)
        super.init()
        clipsToBounds = true
        highlight.wantsLayer = true
        highlight.layer?.masksToBounds = true
        highlight.layer?.cornerCurve = .continuous
        highlight.layer?.cornerRadius = 8
        detail.alignment = .right
        for text in [name, subtitle, detail] {
            text.maximumNumberOfLines = 1
            text.wantsLayer = true
            text.setAccessibilityElement(false)
        }
        for image in [icon, trailing, indicator, chevron] {
            image.setAccessibilityElement(false)
            image.contentTintColor = .secondaryLabelColor
            image.wantsLayer = true
        }
        chevron.image = symbol("chevron.right", size: 10)
        primary.invoke = { [weak self] in self?.invoke() }
        disclosure.invoke = { [weak self] in self?.expand() }
        // Menu rows usually have only an icon, a title and a hint. AppKit
        // recursively installs every attached layer when the menu opens.
        // Keep unused controls out of that path.
        if style == .menu {
            add(highlight, icon, name, detail, primary)
        } else {
            add(highlight, icon, name, subtitle, detail, trailing, indicator, chevron, primary, disclosure)
        }
        setAccessibilityElement(true)
        configure(item, initial: true)
    }
    public required init?(coder: NSCoder) { nil }

    private func symbol(_ name: String, size: CGFloat) -> NSImage? {
        guard !name.isEmpty else { return nil }
        return symbolImage(named: name)?
            .withSymbolConfiguration(.init(pointSize: size, weight: .regular))
    }

    private var branch: Bool { item.role == .item && item.expanded != nil }
    private var heading: Bool { item.role == .heading }

    private func configure(_ value: NavigationItem<ID>, initial: Bool = false) {
        let previous = item
        item = value
        if style == .menu {
            if !value.subtitle.isEmpty && subtitle.superview == nil {
                addSubview(subtitle, positioned: .below, relativeTo: primary)
            }
            if !value.trailingSymbol.isEmpty && trailing.superview == nil {
                addSubview(trailing, positioned: .below, relativeTo: primary)
            }
            if !value.indicator.isEmpty && indicator.superview == nil {
                addSubview(indicator, positioned: .below, relativeTo: primary)
            }
            if value.expanded != nil && chevron.superview == nil {
                addSubview(chevron, positioned: .below, relativeTo: primary)
                addSubview(disclosure)
            }
        }
        if initial || previous.role != value.role {
            name.font = .systemFont(
                ofSize: heading ? NSFont.smallSystemFontSize : NSFont.systemFontSize,
                weight: heading ? .semibold : .regular)
        }
        if initial || previous.role != value.role || previous.secondary != value.secondary
            || previous.symbolColor != value.symbolColor || previous.indicatorColor != value.indicatorColor
        {
            updateColors()
        }
        if initial || previous.truncatesMiddle != value.truncatesMiddle {
            name.lineBreakMode = value.truncatesMiddle ? .byTruncatingMiddle : .byTruncatingTail
        }
        if initial || previous.title != value.title {
            // A changed grouping needs to be legible on the first frame.
            if !heading { fadeChange(name) }
            name.stringValue = value.title
        }
        if initial || previous.subtitle != value.subtitle {
            if !previous.subtitle.isEmpty && previous.subtitle != value.subtitle { fadeChange(subtitle) }
            subtitle.stringValue = value.subtitle
        }
        if initial || previous.detail != value.detail {
            fadeChange(detail)
            detail.stringValue = value.detail
        }
        if previous.symbol != value.symbol || previous.symbolColor != value.symbolColor { fadeChange(icon) }
        if initial || previous.symbol != value.symbol || previous.symbolSize != value.symbolSize {
            icon.image = symbol(value.symbol, size: value.symbolSize)
        }
        if initial || previous.trailingSymbol != value.trailingSymbol {
            fadeChange(trailing)
            trailing.image = symbol(value.trailingSymbol, size: 12)
        }
        if initial || previous.indicator != value.indicator {
            fadeChange(indicator)
            indicator.image = symbol(value.indicator, size: value.indicator == "circle.fill" ? 7 : 12)
        }
        if initial || previous.toolTip != value.toolTip {
            toolTip = value.toolTip
            primary.toolTip = value.toolTip
        }
        if initial || previous.accessibilityLabel != value.accessibilityLabel || previous.title != value.title {
            let description = value.accessibilityLabel ?? value.title
            setAccessibilityLabel(description)
            primary.setAccessibilityLabel(description)
        }
        if initial || previous.role != value.role || previous.expanded != value.expanded
            || previous.title != value.title || previous.actions != value.actions
        {
            configureActions(value)
        }
        updateControls()
    }

    private func configureActions(_ value: NavigationItem<ID>) {
        primary.isHidden = heading && value.expanded == nil
        disclosure.isHidden = !branch
        let disclosureHelp = (value.expanded == true ? "Collapse " : "Expand ") + value.title
        setAccessibilityRole(primary.isHidden ? .staticText : .row)
        disclosure.setAccessibilityLabel(disclosureHelp)
        setAccessibilityExpanded(value.expanded == true)
        // VoiceOver can retain actions after a row has left the viewport.
        actionGeneration &+= 1
        let generation = actionGeneration
        var actions = [NSAccessibilityCustomAction]()
        if branch {
            actions.append(
                NSAccessibilityCustomAction(name: disclosureHelp) { [weak self] in
                    guard let self, !retiring, generation == actionGeneration else { return false }
                    expand()
                    return true
                })
        }
        while buttons.count < value.actions.count {
            let button = RowButton()
            let index = buttons.count
            button.invoke = { [weak self] in self?.action(index) }
            buttons.append(button)
            addSubview(button)
        }
        for (index, button) in buttons.enumerated() {
            guard value.actions.indices.contains(index) else {
                button.image = nil
                continue
            }
            let entry = value.actions[index]
            button.image = symbol(entry.symbol, size: 12)
            button.setAccessibilityLabel(entry.label)
            actions.append(
                NSAccessibilityCustomAction(name: entry.label) { [weak self] in
                    guard let self, !retiring, actionsEnabled, generation == actionGeneration else { return false }
                    action(index)
                    return true
                })
        }
        accessibleActions = actions
        publishActions()
    }

    private func publishActions() {
        // A branch can still expand while its editing actions are unavailable.
        setAccessibilityCustomActions(
            actionsEnabled ? accessibleActions : Array(accessibleActions.prefix(branch ? 1 : 0)))
    }

    private func fadeChange(_ view: NSView) {
        guard animate else { return }
        let fade = CATransition()
        fade.type = .fade
        fade.duration = 0.14
        view.layer?.add(fade, forKey: "content")
    }

    // A pressed button can still receive a mouse-up or run a nested AppKit
    // tracking loop. Never bind that button to a different conversation.
    var canRecycle: Bool {
        !primary.pressed && !disclosure.pressed && !buttons.contains(where: \.pressed)
    }

    /// Spare rows have no input targets or accessible content.
    func park() {
        retiring = true
        animate = false
        setAccessibilityElement(false)
        setHovered(false)
        invoke = {}
        expand = {}
        action = { _ in }
        contextMenu = { nil }
        pointed = nil
        beginDrag = nil
        configure(NavigationItem(item.id, ""))
        for view in [name, subtitle, detail, icon, trailing, indicator] {
            view.layer?.removeAnimation(forKey: "content")
        }
    }

    func display(_ slot: NavigationLayout<ID>.Slot, selected: Bool, animated: Bool) {
        animate = animated && !retiring
        if slot.item != item { configure(slot.item) }
        if metrics != slot.current {
            metrics = slot.current
            needsLayout = true
        }
        if retiring != slot.retiring {
            retiring = slot.retiring
            setAccessibilityElement(!retiring)
            if retiring { setHovered(false) }
        }
        if self.selected != selected {
            self.selected = selected
            setAccessibilitySelected(selected)
            if style == .menu { updateColors() }
            updateHighlight()
        }
        if alphaValue != metrics.opacity { alphaValue = metrics.opacity }
    }

    public override func hitTest(_ point: NSPoint) -> NSView? {
        retiring ? nil : super.hitTest(point)
    }
    public override func menu(for event: NSEvent) -> NSMenu? { contextMenu() }
    public override func accessibilityChildren() -> [Any]? { [] }

    public override func accessibilityPerformShowMenu() -> Bool {
        guard !retiring, let menu = contextMenu() else { return false }
        return menu.popUp(positioning: nil, at: .init(x: bounds.midX, y: bounds.midY), in: self)
    }

    public override func accessibilityPerformPress() -> Bool {
        guard !retiring, !primary.isHidden else { return false }
        invoke()
        return true
    }

    public override func mouseMoved(with event: NSEvent) {
        guard let pointed else { return super.mouseMoved(with: event) }
        // A few points of the next row can lie inside the bottom margin.
        guard !retiring, !selected, item.role == .item, receivesHover(at: event.locationInWindow),
            visibleRect.contains(CGPoint(x: bounds.midX, y: bounds.midY))
        else { return }
        pointed()
    }

    public override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if style == .menu {
            // Filtering and keyboard reveals can move a row under a stationary
            // pointer. Only actual mouse movement should take over selection.
            if tracking == nil {
                let area = NSTrackingArea(
                    rect: .zero, options: [.activeInKeyWindow, .mouseMoved, .inVisibleRect],
                    owner: self, userInfo: nil)
                addTrackingArea(area)
                tracking = area
            }
            return
        }
        if tracking == nil {
            let area = NSTrackingArea(
                rect: .zero, options: [.activeInKeyWindow, .mouseEnteredAndExited, .inVisibleRect],
                owner: self, userInfo: nil)
            addTrackingArea(area)
            tracking = area
        }
        guard let window, window.isKeyWindow else {
            setHovered(false)
            return
        }
        let location = window.mouseLocationOutsideOfEventStream
        setHovered(visibleRect.contains(convert(location, from: nil)) && receivesHover(at: location))
    }

    public func cancelHover() { setHovered(false) }
    public override func mouseEntered(with event: NSEvent) {
        setHovered(receivesHover(at: event.locationInWindow))
    }
    public override func mouseExited(with event: NSEvent) { setHovered(false) }
    func setHovered(_ flag: Bool) {
        let value = flag && !retiring && !primary.isHidden
        guard value != hovered else { return }
        hovered = value
        updateControls()
        updateHighlight()
    }

    public override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateHighlight()
    }

    private func updateColors() {
        let text: NSColor? = style == .menu && selected ? .selectedMenuItemTextColor : nil
        name.textColor = text ?? (heading || item.secondary ? .secondaryLabelColor : .labelColor)
        subtitle.textColor = text ?? .secondaryLabelColor
        detail.textColor = text ?? .secondaryLabelColor
        icon.contentTintColor = text ?? item.symbolColor
        trailing.contentTintColor = text ?? .secondaryLabelColor
        indicator.contentTintColor = text ?? item.indicatorColor
    }

    // Hover and selection follow the input immediately, even while rows move.
    private func updateHighlight() {
        guard let layer = highlight.layer else { return }
        let fill: NSColor
        if style == .menu {
            fill = selected ? .controlAccentColor : .clear
        } else {
            fill = selected ? .systemFill : hovered && !heading ? .tertiarySystemFill : .clear
        }
        effectiveAppearance.performAsCurrentDrawingAppearance {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            layer.backgroundColor = fill.cgColor
            CATransaction.commit()
        }
    }

    private func updateControls() {
        let showDisclosure = branch || (hovered && item.expanded != nil)
        chevron.isHidden = !showDisclosure
        icon.isHidden = item.symbol.isEmpty || (showDisclosure && !branch)
        for (index, button) in buttons.enumerated() {
            button.isHidden = !actionsEnabled || !hovered || !item.actions.indices.contains(index)
        }
        let showingActions = actionsEnabled && hovered && !item.actions.isEmpty
        trailing.isHidden = item.trailingSymbol.isEmpty || showingActions
        indicator.isHidden = item.indicator.isEmpty || showingActions
        needsLayout = true
    }

    public override func layout() {
        super.layout()
        let w = bounds.width
        // During disclosure the row is clipped by its frame. Keep glyphs
        // and buttons at their natural size throughout the fold.
        let h = metrics.contentHeight
        let inset = style.inset
        let x = inset + 10 + metrics.indent
        highlight.place(inset, 0, w - 2 * inset, bottomCornerRadius > 0 ? h : h - 1)
        if style == .menu { layoutMenuCorners() }
        primary.place(inset, 0, w - 2 * inset, h)
        // The hit area includes the gap below the highlight. Center the visible contents over the fill.
        let y = heading ? h - 12 : highlight.frame.midY
        icon.place(x, y - 9, 18, 18)
        var end = w - inset - 10
        if !chevron.isHidden {
            let origin = heading ? end - 16 : branch ? x - 17 : x + 1
            chevron.frameCenterRotation = 0
            chevron.place(origin, y - 8, 16, 16)
            chevron.frameCenterRotation = 90 * metrics.disclosure
            if heading { end -= 22 }
            if branch { disclosure.place(origin - 2, 0, 20, h) }
        }
        for control in buttons.reversed() where !control.isHidden {
            control.place(end - 20, y - 11, 22, 22)
            end -= 24
        }
        if !trailing.isHidden {
            trailing.place(end - 16, y - 8, 16, 16)
            end -= 23
        }
        if !indicator.isHidden {
            indicator.place(end - 16, y - 8, 16, 16)
            end -= 21
        }
        let start = heading ? inset + 12 : x + (item.symbol.isEmpty ? 0 : 25)
        // A label cell needs two points on either side of its intrinsic text.
        // Keep the title legible even beside a long project path.
        let detailWidth = item.detail.isEmpty ? 0 : ceil(detail.intrinsicContentSize.width + 4)
        let width = style == .menu ? min(detailWidth, max(0, (end - start) * 0.55)) : detailWidth
        let room = end - start - width - 7
        detail.isHidden =
            item.detail.isEmpty || (actionsEnabled && hovered && !item.actions.isEmpty)
            || (!trailing.isHidden && name.intrinsicContentSize.width > room)
        if !detail.isHidden {
            detail.place(end - width, y - 8, width, 16)
            end -= width + 7
        }
        let titleHeight = name.intrinsicContentSize.height
        name.place(start, y - titleHeight / 2 - metrics.subtitle * 8, end - start, titleHeight)
        if subtitle.superview != nil {
            subtitle.alphaValue = metrics.subtitle
            subtitle.place(start, y + 1, end - start, 15)
        }
    }

    // Preserve the normal top corners and clip only the two bottom corners.
    // The highlight is an unflipped view, so its bottom edge is at minY.
    private func layoutMenuCorners() {
        guard let layer = highlight.layer else { return }
        guard bottomCornerRadius > 0 else {
            layer.mask = nil
            return
        }
        let mask = layer.mask ?? CALayer()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        mask.frame = highlight.bounds
        mask.backgroundColor = NSColor.black.cgColor
        mask.cornerCurve = .continuous
        mask.maskedCorners = [.layerMinXMinYCorner, .layerMaxXMinYCorner]
        mask.cornerRadius = bottomCornerRadius
        layer.mask = mask
        CATransaction.commit()
    }
}
