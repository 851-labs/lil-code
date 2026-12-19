import AppKit

/// The drag stays in the containing split's coordinate system, including when
/// the same view is embedded in a resizable Pixelbook preview.
public final class PanelDivider: Surface {
    public enum Edge { case leading, trailing }
    private let edge: Edge
    private let separator = WindowSeparator(.vertical)
    private let handle = NSView()
    private var dragOffset: CGFloat?
    /// Draw a continuous separator but reserve the toolbar intersection.
    public var topInset: CGFloat = 0 {
        didSet { if oldValue != topInset { needsLayout = true } }
    }
    private var resizeArea: NSRect {
        bounds.divided(atDistance: max(0, topInset), from: .minYEdge).remainder
    }
    public var resize: (CGFloat) -> Void = { _ in }
    public var reset: () -> Void = {}

    public init(_ edge: Edge) {
        self.edge = edge
        super.init()
        let name = edge == .leading ? "sidebar" : "inspector"
        setAccessibilityRole(.splitter)
        setAccessibilityLabel("Resize " + name)
        setAccessibilityOrientation(.vertical)
        handle.setAccessibilityElement(false)
        handle.toolTip = "Drag to resize the " + name + ". Double-click to restore its width."
        addSubview(separator)
        addSubview(handle)
    }

    public required init?(coder: NSCoder) { nil }
    public override var mouseDownCanMoveWindow: Bool { false }
    public override func resetCursorRects() {
        if !resizeArea.isEmpty { addCursorRect(resizeArea, cursor: .resizeLeftRight) }
    }
    public override func hitTest(_ point: NSPoint) -> NSView? { super.hitTest(point) == nil ? nil : self }

    public override func mouseDown(with event: NSEvent) {
        dragOffset = nil
        guard let parent = superview, resizeArea.contains(convert(event.locationInWindow, from: nil)) else {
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
        if handle.frame != resizeArea {
            handle.frame = resizeArea
            window?.invalidateCursorRects(for: self)
        }
        separator.place(bounds.midX - 1, 0, 1, bounds.height)
    }
}
