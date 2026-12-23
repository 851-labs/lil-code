import AppKit

/// The cell consumes drag events inside its own tracking loop. Observe its
/// local positions without replacing AppKit's selection or release handling.
private final class ToolbarSegmentCell: NSSegmentedCell {
    override func continueTracking(last: NSPoint, current: NSPoint, in controlView: NSView) -> Bool {
        (controlView as? ToolbarSegments)?.trackPointer(at: current)
        return super.continueTracking(last: last, current: current, in: controlView)
    }

    override func stopTracking(last: NSPoint, current: NSPoint, in controlView: NSView, mouseIsUp: Bool) {
        (controlView as? ToolbarSegments)?.trackPointer(at: current)
        super.stopTracking(last: last, current: current, in: controlView, mouseIsUp: mouseIsUp)
    }
}

/// AppKit owns hit testing, keyboard navigation, accessibility and dispatch.
/// A borderless control loses the native bezel's feedback, so highlight just
/// the enabled segment under the pointer inside the shared glass surface.
open class ToolbarSegments: NSSegmentedControl, HoverTracking {
    public var onPress: (Int) -> Void = { _ in }
    let feedback = Surface(.labelColor)
    weak var glass: NSView?
    var divider: Surface? { nil }
    private var pointer: CGPoint?
    private var pressing = false

    public init(_ label: String, items: [(symbol: String, help: String)], width: CGFloat) {
        precondition(!items.isEmpty)
        super.init(frame: NSRect(x: 0, y: 0, width: width, height: 36))
        if #available(macOS 26, *) { cell = ToolbarSegmentCell() }
        setAccessibilityLabel(label)
        segmentCount = items.count
        trackingMode = .momentary
        segmentDistribution = .fillEqually
        var symbol = NSImage.SymbolConfiguration(pointSize: NSFont.systemFontSize, weight: .medium, scale: .large)
        if #available(macOS 26, *) {
            controlSize = .extraLarge
            // A template image inherits the muted borderless tint even when enabled.
            symbol = symbol.applying(.init(paletteColors: [.textColor]))
            feedback.setAccessibilityElement(false)
            feedback.alphaValue = 0
            feedback.layer?.masksToBounds = true
            addTrackingArea(
                NSTrackingArea(
                    rect: .zero,
                    options: [
                        .mouseEnteredAndExited, .mouseMoved, .activeInKeyWindow,
                        .enabledDuringMouseDrag, .inVisibleRect,
                    ], owner: self, userInfo: nil))
        } else {
            controlSize = .large
        }
        for (index, item) in items.enumerated() {
            let image = NSImage(systemSymbolName: item.symbol, accessibilityDescription: item.help)
            // Avoid AppKit's 40-point minimum shifting a compact group's second hit target.
            setWidth(width / CGFloat(items.count), forSegment: index)
            setImage(image?.withSymbolConfiguration(symbol), forSegment: index)
            setToolTip(item.help, forSegment: index)
        }
        target = self
        action = #selector(activate)
    }
    public required init?(coder: NSCoder) { nil }

    // AppKit changes the cell's alignment insets when the same view moves
    // into an NSToolbar. A borderless control fills the glass exactly.
    public override var alignmentRectInsets: NSEdgeInsets {
        if cell?.isBordered == false { return NSEdgeInsets() }
        return super.alignmentRectInsets
    }

    @objc private func activate() {
        guard isEnabled, selectedSegment >= 0, isEnabled(forSegment: selectedSegment) else { return }
        onPress(selectedSegment)
    }

    public override var isEnabled: Bool { didSet { updateFeedback() } }
    public override func setEnabled(_ enabled: Bool, forSegment segment: Int) {
        super.setEnabled(enabled, forSegment: segment)
        updateFeedback()
    }

    public override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        point(at: event)
    }
    public override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        point(at: event)
    }
    public override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        cancelHover()
    }

    public func cancelHover() {
        guard pointer != nil, !pressing else { return }
        pointer = nil
        updateFeedback()
    }

    public override func mouseDown(with event: NSEvent) {
        trackPress(event) { super.mouseDown(with: event) }
    }

    func trackPress(_ event: NSEvent, perform: () -> Void) {
        pressing = true
        point(at: event)
        perform()
        pressing = false
        pointer = window.flatMap { hoverPoint($0.mouseLocationOutsideOfEventStream) }
        updateFeedback()
    }

    fileprivate func trackPointer(at point: CGPoint) {
        guard pressing else { return }
        pointer = point
        updateFeedback()
    }

    private func hoverPoint(_ location: CGPoint) -> CGPoint? {
        pressing || receivesHover(at: location) ? convert(location, from: nil) : nil
    }

    private func point(at event: NSEvent) {
        pointer = hoverPoint(event.locationInWindow)
        updateFeedback()
    }

    private func feedbackFrame(column: Int, width: CGFloat) -> CGRect {
        // Inset the outer highlights by four points to match AppKit's glyph
        // alignment in both the compact actions and the wider history control.
        let inset: CGFloat = 4
        let w = min(30, max(0, width - 2))
        let center = (CGFloat(column) + 0.5) * width
        let x = min(max(inset, center - w / 2), bounds.width - inset - w)
        return CGRect(x: x, y: inset, width: w, height: bounds.height - 2 * inset)
    }

    func updateFeedback() {
        guard glass != nil, segmentCount > 0 else { return }
        let width = bounds.width / CGFloat(segmentCount)
        let column = pointer.flatMap { point -> Int? in
            guard bounds.contains(point), width > 0 else { return nil }
            return min(segmentCount - 1, Int(point.x / width))
        }
        let enabled: Bool
        if let column {
            let index = userInterfaceLayoutDirection == .rightToLeft ? segmentCount - 1 - column : column
            enabled = isEnabled && isEnabled(forSegment: index)
        } else {
            enabled = isEnabled && (0..<segmentCount).contains(where: isEnabled(forSegment:))
        }
        guard let column, enabled else {
            updateGlass(enabled: enabled, pressed: false)
            divider?.isHidden = false
            feedback.layer?.removeAnimation(forKey: "light")
            feedback.alphaValue = 0
            return
        }
        divider?.isHidden = true
        feedback.frame = feedbackFrame(column: column, width: width)
        feedback.layer?.cornerRadius = feedback.frame.height / 2
        updateGlass(enabled: true, pressed: pressing)
        let dark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        let opacity: CGFloat = pressing ? (dark ? 0.14 : 0.10) : (dark ? 0.10 : 0.07)
        guard feedback.alphaValue != opacity else { return }
        let previous = feedback.alphaValue
        feedback.alphaValue = opacity
        if FrameClock.canAnimate(self) {
            let light = CABasicAnimation(keyPath: "opacity")
            light.fromValue = previous
            light.toValue = opacity
            light.duration = pressing ? 0.06 : 0.14
            light.timingFunction = CAMediaTimingFunction(name: .easeOut)
            feedback.layer?.add(light, forKey: "light")
        }
    }
}
