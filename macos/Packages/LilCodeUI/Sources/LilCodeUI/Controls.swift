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

extension NSScrollView {
    // Short examples on a scrolling page should not trap the wheel.
    // An overflowing list or editor keeps its own scrolling and momentum.
    func forwardScrollIfContentFits(_ event: NSEvent) -> Bool {
        guard let documentView, documentView.frame.height <= contentSize.height,
            let parent = enclosingScrollView
        else { return false }
        parent.scrollWheel(with: event)
        return true
    }
}

/// A wide block can pan sideways, but the enclosing document owns every vertical gesture.
public final class HorizontalScrollView: NSScrollView {
    private var panning = false

    public init() {
        super.init(frame: .zero)
        drawsBackground = false
        hasHorizontalScroller = true
        hasVerticalScroller = false
        verticalScrollElasticity = .none
        autohidesScrollers = true
        scrollerStyle = .overlay
        automaticallyAdjustsContentInsets = false
    }
    public required init?(coder: NSCoder) { nil }

    public override func scrollWheel(with event: NSEvent) {
        let x = abs(event.scrollingDeltaX)
        let y = abs(event.scrollingDeltaY)
        // Trackpads also send zero-delta events. Send the end of a pan to
        // the same scroller without claiming the start of a vertical swipe.
        let ending = !event.phase.intersection([.ended, .cancelled]).isEmpty || event.momentumPhase == .ended
        if !ending || x + y > 0 {
            panning = x > y && (documentView?.frame.width ?? 0) > contentSize.width
        }
        if panning {
            super.scrollWheel(with: event)
        } else {
            enclosingScrollView?.scrollWheel(with: event)
        }
    }
}

private final class DocumentScrollView: NSScrollView {
    var forwardsAtEdges = false

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if forwardsAtEdges {
            verticalScrollElasticity = enclosingScrollView == nil ? .automatic : .none
        }
    }

    override func scrollWheel(with event: NSEvent) {
        if forwardScrollIfContentFits(event) { return }
        // An embedded transcript can be taller than its preview. At either
        // limit the page should start moving on the very first outward tick.
        if forwardsAtEdges, let parent = enclosingScrollView, let documentView {
            let dy = documentView.isFlipped ? event.scrollingDeltaY : -event.scrollingDeltaY
            let visible = documentVisibleRect
            if (dy > 0 && visible.minY <= documentView.bounds.minY)
                || (dy < 0 && visible.maxY >= documentView.bounds.maxY)
            {
                parent.scrollWheel(with: event)
                return
            }
        }
        super.scrollWheel(with: event)
    }
}

@MainActor public func scrollView(_ document: NSView, forwardsAtEdges: Bool = false) -> NSScrollView {
    let scroll = DocumentScrollView()
    scroll.forwardsAtEdges = forwardsAtEdges
    scroll.drawsBackground = false
    scroll.hasVerticalScroller = true
    scroll.autohidesScrollers = true
    scroll.scrollerStyle = .overlay
    scroll.automaticallyAdjustsContentInsets = false
    scroll.documentView = document
    return scroll
}

/// Closure-based target/action convenience. AppKit owns drawing, interaction,
/// keyboard focus, accessibility and control metrics.
open class Tool: NSButton {
    /// Emphasis never assigns a default key. Approval must be deliberate.
    public enum Role { case standard, primary, destructive }
    /// Ghost buttons keep their hit area and reveal a bezel on hover or press.
    public enum Style { case standard, ghost }

    public var role: Role {
        didSet { if role != oldValue { updateRole() } }
    }
    public var invoke: () -> Void = {}
    public var icon: String { didSet { if oldValue != icon { updateImage() } } }
    public var iconSize: CGFloat = 13 {
        didSet { symbolConfiguration = .init(pointSize: iconSize, weight: .regular) }
    }
    public var fitted: CGFloat { ceil(fittingSize.width) }

    public init(
        _ icon: String = "", _ text: String = "", tip: String? = nil, role: Role = .standard,
        style: Style = .standard, size: NSControl.ControlSize = .regular
    ) {
        self.icon = icon
        self.role = role
        super.init(frame: .zero)
        title = text
        controlSize = size
        if style == .ghost {
            bezelStyle = .accessoryBar
            showsBorderOnlyWhileMouseInside = true
        }
        if #available(macOS 26, *) { borderShape = .capsule }
        toolTip = tip ?? (text.isEmpty ? nil : text)
        target = self
        action = #selector(pressed)
        updateRole()
        updateImage()
        setAccessibilityLabel(tip ?? text)
    }
    public required init?(coder: NSCoder) { nil }

    /// A symbol-only action with a circular bezel and a spoken name.
    public static func circular(_ icon: String, tip: String, style: Style = .standard) -> Tool {
        let button = Tool(icon, tip: tip, style: style, size: .large)
        if #available(macOS 26, *) {
            button.borderShape = .circle
        } else if style == .standard {
            button.bezelStyle = .circular
        }
        return button
    }

    public static func checkbox(_ title: String) -> NSButton {
        NSButton(checkboxWithTitle: title, target: nil, action: nil)
    }

    @objc private func pressed() { if isEnabled { invoke() } }

    private func updateRole() {
        hasDestructiveAction = role == .destructive
        switch role {
        case .standard: bezelColor = nil
        case .primary: bezelColor = .controlAccentColor
        case .destructive: bezelColor = .systemRed
        }
    }

    private func updateImage() {
        image = icon.isEmpty ? nil : NSImage(systemSymbolName: icon, accessibilityDescription: nil)
        imagePosition = image == nil ? .noImage : title.isEmpty ? .imageOnly : .imageLeading
    }

    public func caption(_ name: String, accessibility: String? = nil) {
        if toolTip == title || toolTip == nil { toolTip = accessibility ?? name }
        if title != name {
            title = name
            updateImage()
        }
        setAccessibilityLabel(accessibility ?? name)
    }

    public func choose(_ values: [String], current: String, select: @escaping (String) -> Void) {
        let menu = NSMenu()
        for value in values {
            let item = NSMenuItem(title: value, action: #selector(pick(_:)), keyEquivalent: "")
            item.target = self
            item.state = value == current ? .on : .off
            menu.addItem(item)
        }
        choice = select
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: isFlipped ? bounds.maxY + 4 : -4), in: self)
        choice = nil
    }
    private var choice: ((String) -> Void)?
    @objc private func pick(_ sender: NSMenuItem) { choice?(sender.title) }
}
