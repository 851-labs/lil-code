import AppKit

/// The drag stays in the containing split's coordinate system, including when
/// the same view is embedded in a resizable Pixelbook preview.
public final class PanelDivider: Surface {
    public enum Edge { case leading, trailing }
    private let edge: Edge
    private let separator = WindowSeparator(.vertical)
    private var dragOffset: CGFloat?
    public var resize: (CGFloat) -> Void = { _ in }
    public var reset: () -> Void = {}

    public init(_ edge: Edge) {
        self.edge = edge
        super.init()
        let name = edge == .leading ? "sidebar" : "inspector"
        setAccessibilityRole(.splitter)
        setAccessibilityLabel("Resize " + name)
        setAccessibilityOrientation(.vertical)
        toolTip = "Drag to resize the " + name + ". Double-click to restore its width."
        addSubview(separator)
    }

    public required init?(coder: NSCoder) { nil }
    public override var mouseDownCanMoveWindow: Bool { false }
    public override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    public override func resetCursorRects() {
        addCursorRect(bounds, cursor: .resizeLeftRight)
    }
    public override func hitTest(_ point: NSPoint) -> NSView? { super.hitTest(point) == nil ? nil : self }

    public override func mouseDown(with event: NSEvent) {
        dragOffset = nil
        guard let parent = superview, bounds.contains(convert(event.locationInWindow, from: nil)) else {
            return
        }
        if event.clickCount == 2 {
            reset()
            return
        }
        dragOffset = parent.convert(event.locationInWindow, from: nil).x - frame.midX
    }
    public override func mouseDragged(with event: NSEvent) {
        guard let parent = superview, let dragOffset else { return }
        let x = parent.convert(event.locationInWindow, from: nil).x - dragOffset
        resize((edge == .leading ? x : parent.bounds.width - x).rounded())
    }

    public override func mouseUp(with event: NSEvent) { dragOffset = nil }

    public override func layout() {
        super.layout()
        separator.place(bounds.midX - 1, 0, 1, bounds.height)
    }
}
