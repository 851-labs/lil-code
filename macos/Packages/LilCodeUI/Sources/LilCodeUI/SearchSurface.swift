import AppKit

/// Keep the menu and command palette on the same in-window material. The
/// search field and outer panel share a center at each of the top corners.
@MainActor
struct SearchSurface {
    let panel: NSView
    let contents = Surface()

    init() {
        if #available(macOS 26, *) {
            let glass = NSGlassEffectView()
            glass.contentView = contents
            panel = glass
        } else {
            let effect = NSVisualEffectView()
            effect.material = .popover
            effect.blendingMode = .withinWindow
            effect.wantsLayer = true
            effect.layer?.masksToBounds = true
            effect.addSubview(contents)
            panel = effect
        }
    }

    func layout(headerHeight: CGFloat) {
        let radius = headerHeight / 2
        if #available(macOS 26, *), let glass = panel as? NSGlassEffectView {
            glass.cornerRadius = radius
        } else {
            panel.layer?.cornerRadius = radius
        }
        contents.frame = panel.bounds
    }
}
