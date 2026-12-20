import AppKit
import LilCodeUI

class WelcomeButton: NSButton {
    override var acceptsFirstResponder: Bool { isEnabled }

    override func keyDown(with event: NSEvent) {
        guard event.modifierFlags.intersection([.command, .option, .control]).isEmpty else {
            super.keyDown(with: event)
            return
        }
        switch event.keyCode {
        case 36, 49, 76:
            if !event.isARepeat { performClick(nil) }
        case 48:
            if event.modifierFlags.contains(.shift) {
                window?.selectPreviousKeyView(self)
            } else {
                window?.selectNextKeyView(self)
            }
        case 125: window?.selectNextKeyView(self)
        case 126: window?.selectPreviousKeyView(self)
        default: super.keyDown(with: event)
        }
    }
}

final class SubscriptionButton: WelcomeButton {
    let provider: WelcomeView.Provider
    private let mark = NSImageView()
    private let name = label("", 15, .labelColor, .semibold)
    private let plan = label("", 13, .secondaryLabelColor)
    private let arrow = NSImageView()
    private var hovering = false { didSet { needsDisplay = true } }

    init(_ provider: WelcomeView.Provider) {
        self.provider = provider
        super.init(frame: .zero)
        isBordered = false
        focusRingType = .exterior
        let symbol: HarnessSymbol = provider == .codex ? .codex : .claudeCode
        mark.image = symbolImage(named: symbol.rawValue)
        mark.symbolConfiguration = .init(pointSize: 25, weight: .regular)
        mark.contentTintColor = provider == .codex ? .labelColor : .systemOrange
        arrow.image = NSImage(systemSymbolName: "chevron.right", accessibilityDescription: nil)
        arrow.symbolConfiguration = .init(pointSize: 12, weight: .semibold)
        arrow.contentTintColor = .secondaryLabelColor
        add(mark, name, plan, arrow)
        for view in subviews { view.setAccessibilityElement(false) }
        addTrackingArea(
            NSTrackingArea(
                rect: .zero, options: [.mouseEnteredAndExited, .inVisibleRect, .activeInKeyWindow],
                owner: self, userInfo: nil))
    }

    required init?(coder: NSCoder) { nil }

    func configure(installed: Bool) {
        let tool = provider == .codex ? "Codex" : "Claude Code"
        let account = provider == .codex ? "ChatGPT" : "Claude"
        name.stringValue = installed ? "Continue with \(tool)" : "Set up \(tool)"
        plan.stringValue = installed ? "Use your \(account) subscription" : "Connect your \(account) subscription"
        // VoiceOver can land on the native button cell rather than this view.
        title = "\(name.stringValue). \(plan.stringValue)."
        setAccessibilityLabel(title)
        setAccessibilityHelp(installed ? "Use the sign-in on this Mac." : "\(tool) wasn’t found on this Mac.")
    }

    override var isFlipped: Bool { true }
    override var isEnabled: Bool {
        didSet { alphaValue = isEnabled ? 1 : 0.55 }
    }

    override func hitTest(_ point: NSPoint) -> NSView? { super.hitTest(point) == nil ? nil : self }
    override func mouseEntered(with event: NSEvent) { hovering = true }
    override func mouseExited(with event: NSEvent) { hovering = false }

    override func layout() {
        super.layout()
        mark.place(15, 13, 38, 38)
        name.place(64, 12, bounds.width - 100, 20)
        plan.place(64, 34, bounds.width - 100, 18)
        arrow.place(bounds.width - 36, 22, 18, 20)
    }

    private var shape: NSBezierPath {
        NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 16, yRadius: 16)
    }

    override var focusRingMaskBounds: NSRect { bounds }
    override func drawFocusRingMask() { shape.fill() }

    override func draw(_ dirtyRect: NSRect) {
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let opacity = dark ? 0.09 : 0.75
        NSColor.white.withAlphaComponent(opacity).setFill()
        shape.fill()
        if (hovering || isHighlighted) && isEnabled {
            NSColor.controlAccentColor.withAlphaComponent(isHighlighted ? 0.16 : 0.06).setFill()
            shape.fill()
            NSColor.controlAccentColor.withAlphaComponent(0.45).setStroke()
        } else {
            NSColor.separatorColor.setStroke()
        }
        shape.stroke()
    }
}
