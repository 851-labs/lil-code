import AppKit

/// Keep the menu and command palette on the same in-window material. The
/// search field and outer panel share a center at each of the top corners.
@MainActor
struct SearchSurface {
    let panel: NSView
    let contents = Surface()
    let field = NSSearchField()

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

    func setUpSearch(
        placeholder: String, label: String, results: NSView, delegate: NSSearchFieldDelegate
    ) {
        field.controlSize = .large
        field.placeholderString = placeholder
        field.sendsSearchStringImmediately = true
        field.delegate = delegate
        field.setAccessibilityLabel(label)
        field.setAccessibilityLinkedUIElements([results])
        field.focusRingType = .none
        field.cell?.focusRingType = .none
    }

    /// The native field editor keeps text selection and input method commands.
    func handle(
        _ command: Selector, in editor: NSTextView,
        move: (Int) -> Void, choose: () -> Void, dismiss: () -> Void
    ) -> Bool {
        guard !editor.hasMarkedText() else { return false }
        switch command {
        case #selector(NSResponder.moveUp(_:)): move(-1)
        case #selector(NSResponder.moveDown(_:)): move(1)
        case #selector(NSResponder.insertNewline(_:)): choose()
        case #selector(NSResponder.cancelOperation(_:)): dismiss()
        default: return false
        }
        return true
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
