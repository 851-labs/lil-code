import AppKit
import MisoMacUI

/// The toolbar owns its titles and the content view owns the movable panes.
package class AppWindow: NSWindow {
    package var toolbarControls: [NSView] = []

    package enum ToolbarLeadingItem {
        case toggle(ToolbarPanelButton)
        case fixed(CGFloat)
    }

    package func configureToolbar(
        _ identifier: NSToolbar.Identifier, title: ToolbarTitle, backdrops: [ToolbarBackdrop],
        navigation: (NSView, ToolbarLeadingItem)? = nil
    ) {
        titleVisibility = .hidden
        toolbarStyle = .unified
        let windowTitle: ToolbarTitle?
        if #available(macOS 26, *) {
            windowTitle = title
            for backdrop in backdrops { backdrop.useSystemScrollEdge() }
        } else {
            windowTitle = nil
        }
        let bar = NavigationToolbar(identifier, navigation: navigation, title: windowTitle)
        bar.displayMode = .iconOnly
        toolbar = bar
        titlebarAppearsTransparent = windowTitle == nil
        titlebarSeparatorStyle = .none
        if windowTitle != nil {
            let routing = NSTitlebarAccessoryViewController()
            routing.layoutAttribute = .top
            routing.view = ToolbarHitArea(frame: .zero)
            addTitlebarAccessoryViewController(routing)
        }
        isMovableByWindowBackground = false
        if let (actions, sidebar) = navigation {
            layoutIfNeeded()
            bar.alignNavigation(actions, sidebar: sidebar)
        }
    }

    package func showToolbarPicker(_ picker: ToolbarPicker?) {
        (toolbar as? NavigationToolbar)?.showPicker(picker)
    }

    func positionActions(at x: CGFloat) {
        (toolbar as? NavigationToolbar)?.positionActions(at: x)
    }

    enum TitleBarAction {
        case zoom, minimize, none

        init(preference: String?, legacyMinimize: Bool) {
            switch preference?.lowercased() {
            case "minimize": self = .minimize
            case "none": self = .none
            case nil: self = legacyMinimize ? .minimize : .zoom
            // These windows have no custom standard frame. Zoom fills the
            // available screen, then restores the user's last frame.
            default: self = .zoom
            }
        }
    }

    var titleBarAction: TitleBarAction {
        let defaults = UserDefaults.standard
        return TitleBarAction(
            preference: defaults.string(forKey: "AppleActionOnDoubleClick"),
            legacyMinimize: defaults.bool(forKey: "AppleMiniaturizeOnDoubleClick"))
    }

    func isTitleBarPress(_ event: NSEvent) -> Bool {
        guard event.type == .leftMouseDown, (1...2).contains(event.clickCount),
            !event.modifierFlags.contains(.control), !styleMask.contains(.fullScreen),
            attachedSheet == nil, let content = contentView, let frameView = content.superview
        else { return false }
        let location = event.locationInWindow
        let point = content.convert(location, from: nil)
        let depth = content.isFlipped ? point.y : content.bounds.maxY - point.y
        guard content.bounds.contains(point), depth < ToolbarLayout(in: self).height,
            let hit = frameView.hitTest(frameView.convert(location, from: nil)),
            hit === content || hit.isDescendant(of: content)
        else { return false }
        return !toolbarControls.contains { view in
            !view.isHiddenOrHasHiddenAncestor && view.bounds.contains(view.convert(location, from: nil))
        }
    }

    package override func sendEvent(_ event: NSEvent) {
        // Real toolbar items sit above the content overlay. Like any other
        // outside click, a press here should only dismiss the palette.
        if event.type == .leftMouseDown, let root = contentView as? Content, !root.palette.isHidden,
            toolbar?.items.contains(where: { item in
                guard let view = item.view else { return false }
                return view.bounds.contains(view.convert(event.locationInWindow, from: nil))
            }) == true
        {
            root.palette.dismiss()
            return
        }
        guard isTitleBarPress(event) else {
            super.sendEvent(event)
            return
        }
        if event.clickCount == 1 {
            if isMovable { performDrag(with: event) }
            return
        }
        switch titleBarAction {
        case .zoom where styleMask.contains(.resizable): performZoom(nil)
        case .minimize where styleMask.contains(.miniaturizable): performMiniaturize(nil)
        default: break
        }
    }
}

/// A full-width, unbordered title tells AppKit where text needs the native
/// scroll edge. Its labels follow the moving panes in content coordinates.
package final class ToolbarTitle: Surface {
    package var arrange: (CGRect) -> Void = { _ in }
    private var area = CGRect.zero
    private weak var owner: NSView?

    package init() {
        super.init()
        setAccessibilityElement(false)
    }
    public required init?(coder: NSCoder) { nil }

    package func position(_ rect: CGRect, in owner: NSView) {
        self.owner = owner
        area = rect
        if superview === owner, frame != rect { frame = rect }
        needsLayout = true
    }

    package override func layout() {
        super.layout()
        guard let owner else { return }
        arrange(superview === owner ? bounds : convert(area, from: owner))
    }

    package override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

/// A nontransparent title bar normally consumes the whole strip. Ask the
/// real toolbar controls first, then let the pane handle its own buttons,
/// splitter and background. Its fixed backdrop stops scrolls at the title.
private final class ToolbarHitArea: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? {
        guard !isHidden, bounds.contains(convert(point, from: superview)),
            let content = window?.contentView, let frame = content.superview, !isDescendant(of: content)
        else { return nil }
        for item in window?.toolbar?.visibleItems ?? [] {
            guard let view = item.view, !view.isHiddenOrHasHiddenAncestor, let parent = view.superview else {
                continue
            }
            if let hit = view.hitTest(parent.convert(point, from: superview)) { return hit }
        }
        return content.hitTest(frame.convert(point, from: superview))
    }
}

/// Empty space between the toggle and actions remains available for dragging.
private final class SidebarSlot: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? {
        let hit = super.hitTest(point)
        return hit === self ? nil : hit
    }
}

/// Keep the actions and title in one toolbar as the panes resize.
private final class NavigationToolbar: NSToolbar, NSToolbarDelegate {
    private var leading: [NSToolbarItem] = []
    private var slotWidth: NSLayoutConstraint?
    private var actionsInset: CGFloat = 0
    private static let midpoint = NSToolbarItem.Identifier("PageMidpoint")
    private static let pickerID = NSToolbarItem.Identifier("PagePicker")
    private var picker: ToolbarPicker?

    init(_ id: Identifier, navigation: (NSView, AppWindow.ToolbarLeadingItem)?, title: ToolbarTitle?) {
        super.init(identifier: id)
        if let (actions, sidebar) = navigation { addNavigation(actions, sidebar: sidebar) }
        if let title {
            title.removeFromSuperview()
            title.widthAnchor.constraint(greaterThanOrEqualToConstant: 120).isActive = true
            title.heightAnchor.constraint(equalToConstant: 36).isActive = true
            let item = NSToolbarItem(itemIdentifier: .init("PaneTitle"))
            item.isNavigational = true
            item.autovalidates = false
            item.view = title
            item.isBordered = false
            leading.append(item)
        }
        delegate = self
    }

    private func addNavigation(_ actions: NSView, sidebar: AppWindow.ToolbarLeadingItem) {
        let slot = SidebarSlot(frame: NSRect(x: 0, y: 0, width: 44, height: 36))
        if case .toggle(let button) = sidebar {
            button.removeFromSuperview()
            slot.addSubview(button)
        }
        slot.setAccessibilityElement(false)
        let width = slot.widthAnchor.constraint(equalToConstant: slot.frame.width)
        slotWidth = width
        let first = Self.item("SidebarSpace", slot, width: width)
        first.isBordered = false
        let trailing = Self.item("Navigation", actions)
        trailing.isBordered = false
        leading = [first, trailing]
    }

    // AppKit varies both the leading margin and the gap between toolbar items.
    // Measure them once the views are in the window, before the sidebar starts moving.
    func alignNavigation(_ actions: NSView, sidebar: AppWindow.ToolbarLeadingItem) {
        guard let slot = leading.first?.view, slot.window != nil, actions.window === slot.window else { return }
        actionsInset = actions.convert(actions.bounds, to: nil).minX - slot.frame.width
        switch sidebar {
        case .toggle(let button):
            let origin = slot.convert(slot.bounds, to: nil).minX
            button.setFrameOrigin(NSPoint(x: 96 - origin, y: 0))
            positionActions(at: 140)
        case .fixed(let width):
            positionActions(at: width + 8)
        }
    }

    func positionActions(at x: CGFloat) {
        let width = x - actionsInset
        if let slotWidth, slotWidth.constant != width { slotWidth.constant = width }
    }

    func showPicker(_ next: ToolbarPicker?) {
        guard picker !== next else { return }
        while items.count > leading.count { removeItem(at: items.count - 1) }
        picker = next
        guard next != nil else { return }
        if leading.isEmpty {
            // On older systems the title lives in the content view. Keep the
            // draggable spacer clear of the sidebar's full resize range.
            centeredItemIdentifiers = [Self.midpoint]
            insertItem(withItemIdentifier: Self.midpoint, at: 0)
            insertItem(withItemIdentifier: .flexibleSpace, at: 1)
        }
        insertItem(withItemIdentifier: Self.pickerID, at: items.count)
    }

    private static func item(_ id: String, _ view: NSView, width: NSLayoutConstraint? = nil) -> NSToolbarItem {
        view.removeFromSuperview()
        (width ?? view.widthAnchor.constraint(equalToConstant: view.frame.width)).isActive = true
        view.heightAnchor.constraint(equalToConstant: view.frame.height).isActive = true
        let item = NSToolbarItem(itemIdentifier: .init(id))
        item.isNavigational = true
        item.autovalidates = false
        item.label = view.accessibilityLabel() ?? ""
        item.view = view
        return item
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        leading.map(\.itemIdentifier)
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar) + [Self.midpoint, .flexibleSpace, Self.pickerID]
    }

    func toolbar(
        _ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        if id == Self.pickerID { return picker?.toolbarItem(identifier: id) }
        if id == Self.midpoint {
            let anchor = NSToolbarItem(itemIdentifier: id)
            anchor.view = NSView(frame: NSRect(x: 0, y: 0, width: 1, height: 1))
            anchor.view?.setAccessibilityElement(false)
            anchor.isBordered = false
            return anchor
        }
        return leading.first { $0.itemIdentifier == id }
    }
}
