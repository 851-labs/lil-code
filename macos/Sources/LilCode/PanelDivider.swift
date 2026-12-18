import AppKit

/// The drag stays in the containing split's coordinate system, including when
/// the same view is embedded in a resizable Playground preview.
final class PanelDivider: Surface {
    enum Edge { case leading, trailing }
    private let edge: Edge
    private let separator = NSBox()
    private var dragOffset: CGFloat = 0
    var resize: (CGFloat) -> Void = { _ in }
    var reset: () -> Void = {}

    init(_ edge: Edge) {
        self.edge = edge
        super.init()
        let name = edge == .leading ? "sidebar" : "inspector"
        setAccessibilityRole(.splitter)
        setAccessibilityLabel("Resize " + name)
        setAccessibilityOrientation(.vertical)
        toolTip = "Drag to resize the " + name + ". Double-click to restore its width."
        separator.boxType = .separator
        addSubview(separator)
    }

    required init?(coder: NSCoder) { nil }
    override var mouseDownCanMoveWindow: Bool { false }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .resizeLeftRight) }
    override func hitTest(_ point: NSPoint) -> NSView? { super.hitTest(point) == nil ? nil : self }

    override func mouseDown(with event: NSEvent) {
        guard let parent = superview else { return }
        if event.clickCount == 2 { reset() }
        dragOffset = parent.convert(event.locationInWindow, from: nil).x - frame.midX
    }
    override func mouseDragged(with event: NSEvent) {
        guard let parent = superview else { return }
        let x = parent.convert(event.locationInWindow, from: nil).x - dragOffset
        resize((edge == .leading ? x : parent.bounds.width - x).rounded())
    }

    override func layout() {
        super.layout()
        separator.place(bounds.midX - 1, 0, 1, bounds.height)
    }
}
