import AppKit
import LilCodeUI

/// A transparent, full-size content view receives the clicks that would
/// normally go to the title bar. Keep AppKit's window actions and drag handling.
package class AppWindow: NSWindow {
    package var toolbarControls: [NSView] = []

    package enum ToolbarLeadingItem {
        case toggle(GlassButton)
        case fixed(CGFloat)
    }

    package func configureToolbar(
        _ identifier: NSToolbar.Identifier, navigation: (NSView, ToolbarLeadingItem)? = nil
    ) {
        titleVisibility = .hidden
        toolbarStyle = .unified
        let bar: NSToolbar
        if let (actions, sidebar) = navigation {
            bar = NavigationToolbar(identifier, actions: actions, sidebar: sidebar)
        } else {
            bar = NSToolbar(identifier: identifier)
        }
        bar.displayMode = .iconOnly
        toolbar = bar
        titlebarAppearsTransparent = true
        titlebarSeparatorStyle = .none
        // Full-size content still receives the transparent title bar's presses.
        // Only hand a press on empty chrome to the window server.
        isMovableByWindowBackground = false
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

/// Empty space between the toggle and actions remains available for dragging.
private final class SidebarSlot: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? {
        let hit = super.hitTest(point)
        return hit === self ? nil : hit
    }
}

/// Place the navigation controls in AppKit's toolbar context. The rest of
/// the title bar stays transparent for the moving pane headers underneath.
private final class NavigationToolbar: NSToolbar, NSToolbarDelegate {
    private let leading: [NSToolbarItem]

    private let slotWidth: NSLayoutConstraint

    init(_ id: Identifier, actions: NSView, sidebar: AppWindow.ToolbarLeadingItem) {
        // AppKit applies four points on either side of a custom toolbar view.
        // Size the first item to place the trailing group without replacing either control.
        let slot = SidebarSlot(frame: NSRect(x: 0, y: 0, width: 44, height: 36))
        switch sidebar {
        case .toggle(let button):
            button.removeFromSuperview()
            slot.addSubview(button)
            button.setFrameOrigin(NSPoint(x: 4, y: 0))
        case .fixed(let width):
            slot.setFrameSize(NSSize(width: width + 12 - Self.leadingInset, height: 36))
        }
        slot.setAccessibilityElement(false)
        slotWidth = slot.widthAnchor.constraint(equalToConstant: slot.frame.width)
        let first = Self.item("SidebarSpace", slot, width: slotWidth)
        first.isBordered = false
        let trailing = Self.item("Navigation", actions)
        trailing.isBordered = false
        leading = [first, trailing]
        super.init(identifier: id)
        delegate = self
    }

    private static let leadingInset: CGFloat = 96

    func positionActions(at x: CGFloat) {
        // Account for AppKit's inset on the unbordered trailing item.
        let width = x - Self.leadingInset + 4
        if slotWidth.constant != width { slotWidth.constant = width }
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
        toolbarDefaultItemIdentifiers(toolbar)
    }

    func toolbar(
        _ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        leading.first { $0.itemIdentifier == id }
    }
}
