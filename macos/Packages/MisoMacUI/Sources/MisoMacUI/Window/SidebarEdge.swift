import AppKit

/// For older systems and mock title bars inside Pixelbook. Keep this view
/// behind toolbar controls and out of mouse and keyboard navigation.
final class SidebarEdge: NSVisualEffectView {
    private let gradient = CAGradientLayer()
    override var isFlipped: Bool { true }

    init() {
        super.init(frame: .zero)
        blendingMode = .withinWindow
        material = .headerView
        state = .active
        wantsLayer = true
        gradient.colors = [NSColor.black.cgColor, NSColor.black.cgColor, NSColor.clear.cgColor]
        gradient.locations = [0, 0.56, 1]
        layer?.mask = gradient
        setAccessibilityElement(false)
    }
    required init?(coder: NSCoder) { nil }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        gradient.frame = bounds
        CATransaction.commit()
    }
}
