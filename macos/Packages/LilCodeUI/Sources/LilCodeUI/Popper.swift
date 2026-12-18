import AppKit

/// An arrowless, in-window host for transient content. Placement uses the
/// window's layout rect, so clipping ancestors of the trigger (such as a
/// scrolling guide) do not clip the menu. The caller supplies the surface.
public final class Popper: NSView {
    public let content: NSView
    public var placement: Placement {
        didSet { if placement != oldValue { reposition() } }
    }
    public var onDismiss: () -> Void = {}
    public var isPresented: Bool { superview != nil }

    private let measure: (CGSize) -> CGSize
    private weak var anchor: NSView?
    private weak var original: NSResponder?
    private var monitor: Any?

    /// Supply a size callback for scrollable content that needs to fit the
    /// available space. Other views default to their AppKit fitting size.
    public init(
        content: NSView, placement: Placement = .init(),
        sizeThatFits: ((CGSize) -> CGSize)? = nil
    ) {
        self.content = content
        self.placement = placement
        measure = sizeThatFits ?? { _ in content.fittingSize }
        super.init(frame: .zero)
        setAccessibilityElement(false)
        addSubview(content)
    }
    public required init?(coder: NSCoder) { nil }
    public override var mouseDownCanMoveWindow: Bool { false }

    @discardableResult
    public func present(relativeTo trigger: NSView) -> Bool {
        guard let window = trigger.window, let root = window.contentView,
            let rect = position(of: trigger, in: window, root: root)
        else { return false }
        if isPresented { dismiss() }
        for case let other as Popper in root.subviews { other.dismiss() }
        anchor = trigger
        original = focusOwner(in: window)
        frame = rect
        root.addSubview(self, positioned: .above, relativeTo: nil)
        layoutSubtreeIfNeeded()

        let center = NotificationCenter.default
        // A scroll or layout pass can move the trigger without a window update.
        // Track only its ancestors, never the scrolling list inside the menu.
        var current: NSView? = trigger
        while let view = current, view !== root {
            center.addObserver(
                self, selector: #selector(geometryChanged),
                name: NSView.frameDidChangeNotification, object: view)
            if let clip = view as? NSClipView {
                clip.postsBoundsChangedNotifications = true
                center.addObserver(
                    self, selector: #selector(geometryChanged),
                    name: NSView.boundsDidChangeNotification, object: clip)
            }
            current = view.superview
        }
        for name in [NSWindow.didUpdateNotification, NSWindow.didResizeNotification] {
            center.addObserver(self, selector: #selector(windowUpdated), name: name, object: window)
        }
        for name in [NSWindow.didResignKeyNotification, NSWindow.willCloseNotification] {
            center.addObserver(self, selector: #selector(windowDismissed), name: name, object: window)
        }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [
            .leftMouseDown, .rightMouseDown, .otherMouseDown, .keyDown,
        ]) { [weak self] event in
            guard let self else { return event }
            return self.handle(event)
        }
        return true
    }

    private func position(of trigger: NSView, in window: NSWindow, root: NSView) -> CGRect? {
        // AppKit's visibleRect can extend beyond the button into an ancestor's
        // clip view. Only the visible part of the button can anchor a menu.
        guard trigger.window === window, !trigger.isHiddenOrHasHiddenAncestor,
            trigger.bounds.intersects(trigger.visibleRect)
        else {
            return nil
        }
        let area = window.contentLayoutRect.intersection(root.convert(root.bounds, to: nil))
        guard
            let rect = placement.frame(
                relativeTo: trigger.convert(trigger.bounds, to: nil), in: area,
                direction: trigger.userInterfaceLayoutDirection, sizeThatFits: measure)
        else { return nil }
        return root.convert(rect, from: nil)
    }

    /// Re-evaluate after the content's preferred size changes.
    public func reposition() {
        guard let root = superview, let window else { return }
        guard let anchor, let rect = position(of: anchor, in: window, root: root) else {
            dismiss()
            return
        }
        if frame != rect { frame = rect }
    }

    public override func layout() {
        super.layout()
        content.frame = bounds
    }

    private func focusOwner(in window: NSWindow) -> NSResponder? {
        if let editor = window.firstResponder as? NSTextView, editor.isFieldEditor {
            return editor.delegate as? NSControl
        }
        return window.firstResponder
    }

    // Return the event for normal dispatch unless the menu consumed it.
    func handle(_ event: NSEvent) -> NSEvent? {
        guard let window else { return event }
        if event.type == .keyDown {
            guard event.window === window, event.keyCode == 53,
                (window.firstResponder as? NSTextView)?.hasMarkedText() != true
            else { return event }
            dismiss()
            return nil
        }
        if event.window === window {
            let point = event.locationInWindow
            if bounds.contains(convert(point, from: nil)) { return event }
            // Let the button's own action toggle this menu closed.
            if event.type == .leftMouseDown, let anchor,
                anchor.bounds.intersection(anchor.visibleRect).contains(anchor.convert(point, from: nil))
            {
                return event
            }
        }
        // Dismiss before dispatch so the same click can focus another field
        // or open a second picker.
        dismiss()
        return event
    }

    public func dismiss() {
        guard isPresented else { return }
        if let window, let original, let focused = focusOwner(in: window) as? NSView,
            focused.isDescendant(of: self), (original as? NSView)?.window === window
        {
            window.makeFirstResponder(original)
        }
        removeFromSuperview()
    }

    @objc private func geometryChanged(_ notification: Notification) { reposition() }

    @objc private func windowUpdated(_ notification: Notification) {
        if let window, let owner = focusOwner(in: window) as? NSView,
            owner !== original, !owner.isDescendant(of: self)
        {
            // A shortcut or Tab moved editing elsewhere. Keep that new focus.
            dismiss()
        } else {
            reposition()
        }
    }
    @objc private func windowDismissed(_ notification: Notification) { dismiss() }

    public override func viewWillMove(toWindow newWindow: NSWindow?) {
        if let window, window !== newWindow {
            let center = NotificationCenter.default
            center.removeObserver(self, name: nil, object: window)
            center.removeObserver(self, name: NSView.frameDidChangeNotification, object: nil)
            center.removeObserver(self, name: NSView.boundsDidChangeNotification, object: nil)
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
            anchor = nil
            original = nil
            onDismiss()
        }
        super.viewWillMove(toWindow: newWindow)
    }
}
