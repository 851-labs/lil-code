import AppKit

/// The drag stays in the containing split's coordinate system, including when
/// the same view is embedded in a resizable Pixelbook preview.
public final class PanelDivider: Surface {
    public enum Edge { case leading, trailing }
    private let edge: Edge
    private let separator = WindowSeparator(.vertical)
    private var dragOffset: CGFloat?
    private var toolbarArea: NSTrackingArea?
    private var overToolbar = false
    private weak var stationaryWindow: NSWindow?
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

    // WindowServer can start moving the window before mouseDown reaches us.
    // Track only the part of this splitter inside the window's title bar.
    public override func updateTrackingAreas() {
        super.updateTrackingAreas()
        let top = window.map { convert($0.contentLayoutRect, from: nil).minY } ?? bounds.minY
        let rect = bounds.divided(atDistance: max(0, top - bounds.minY), from: .minYEdge).slice
        if toolbarArea?.rect == rect { return }
        if let toolbarArea { removeTrackingArea(toolbarArea) }
        toolbarArea = nil
        overToolbar = false
        restoreWindowIfNeeded()
        guard !rect.isEmpty else { return }
        let area = NSTrackingArea(rect: rect, options: [.mouseEnteredAndExited, .activeAlways], owner: self)
        toolbarArea = area
        addTrackingArea(area)
    }

    public override func mouseEntered(with event: NSEvent) {
        guard receivesHover(at: event.locationInWindow) else { return }
        overToolbar = true
        if let window, window.isMovable {
            stationaryWindow = window
            window.isMovable = false
        }
    }

    public override func mouseExited(with event: NSEvent) {
        overToolbar = false
        restoreWindowIfNeeded()
    }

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

    public override func mouseUp(with event: NSEvent) { endDrag() }

    @available(macOS 26, *)
    public override func mouseCancelled(with event: NSEvent) { endDrag() }

    public override func viewWillMove(toWindow newWindow: NSWindow?) {
        if window !== newWindow {
            overToolbar = false
            endDrag()
        }
        super.viewWillMove(toWindow: newWindow)
    }

    public override func viewDidHide() {
        super.viewDidHide()
        overToolbar = false
        endDrag()
    }

    private func endDrag() {
        dragOffset = nil
        restoreWindowIfNeeded()
    }

    private func restoreWindowIfNeeded() {
        // A resize can carry the pointer outside the grip before mouse-up.
        guard !overToolbar, dragOffset == nil else { return }
        stationaryWindow?.isMovable = true
        stationaryWindow = nil
    }

    public override func layout() {
        super.layout()
        separator.place(bounds.midX - 1, 0, 1, bounds.height)
    }
}
