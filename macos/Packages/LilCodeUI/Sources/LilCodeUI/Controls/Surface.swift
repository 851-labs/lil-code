import AppKit

@MainActor public func label(
    _ text: String, _ size: CGFloat = 13, _ color: NSColor = .labelColor,
    _ weight: NSFont.Weight = .regular
) -> NSTextField {
    let field = NSTextField(labelWithString: text)
    field.font = .systemFont(ofSize: size, weight: weight)
    field.textColor = color
    field.lineBreakMode = .byTruncatingTail
    return field
}

extension NSView {
    public func add(_ views: NSView...) { for view in views { addSubview(view) } }
    public func place(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) {
        let rect = CGRect(x: x.rounded(), y: y.rounded(), width: max(0, w.rounded()), height: max(0, h.rounded()))
        if rect != frame { frame = rect }
    }
    public func fadeIn() {
        guard window?.isVisible == true, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 0.3
        fade.toValue = 1
        fade.duration = 0.16
        layer?.add(fade, forKey: "reveal")
    }
}

open class Surface: NSView {
    public override var isFlipped: Bool { true }
    public var fill: NSColor { didSet { needsDisplay = true } }

    public init(_ fill: NSColor = .clear) {
        self.fill = fill
        super.init(frame: .zero)
        wantsLayer = true
    }
    public required init?(coder: NSCoder) { nil }
    open override func draw(_ dirtyRect: NSRect) {
        guard fill != .clear else { return }
        fill.setFill()
        bounds.intersection(dirtyRect).fill()
    }
}
