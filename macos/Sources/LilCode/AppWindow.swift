import AppKit
import LilCodeUI

/// A transparent, full-size content view receives the clicks that would
/// normally go to the title bar. Keep AppKit's window actions and drag handling.
package class AppWindow: NSWindow {
    package var toolbarControls: [NSView] = []

    package func configureToolbar(_ identifier: NSToolbar.Identifier) {
        titleVisibility = .hidden
        toolbarStyle = .unified
        let bar = NSToolbar(identifier: identifier)
        bar.displayMode = .iconOnly
        toolbar = bar
        titlebarAppearsTransparent = true
        titlebarSeparatorStyle = .none
        isMovableByWindowBackground = true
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

    func isTitleBarDoubleClick(_ event: NSEvent) -> Bool {
        guard event.type == .leftMouseDown, event.clickCount == 2,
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
        guard isTitleBarDoubleClick(event) else {
            super.sendEvent(event)
            return
        }
        switch titleBarAction {
        case .zoom where styleMask.contains(.resizable): performZoom(nil)
        case .minimize where styleMask.contains(.miniaturizable): performMiniaturize(nil)
        default: break
        }
    }
}
