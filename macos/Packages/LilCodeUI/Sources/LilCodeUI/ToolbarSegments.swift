import AppKit

/// AppKit owns hit testing, keyboard navigation, accessibility and dispatch.
/// A borderless control loses the native bezel's feedback, so highlight just
/// the enabled segment under the pointer inside the shared glass surface.
open class ToolbarSegments: NSSegmentedControl {
    public var onPress: (Int) -> Void = { _ in }
    let feedback = Surface(.labelColor)
    private var pointer: CGPoint?
    private var pressing = false

    public init(_ label: String, items: [(symbol: String, help: String)], width: CGFloat) {
        precondition(!items.isEmpty)
        super.init(frame: NSRect(x: 0, y: 0, width: width, height: 36))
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
        pointer = nil
        updateFeedback()
    }

    public override func mouseDown(with event: NSEvent) {
        trackPress(event) { super.mouseDown(with: event) }
    }

    func trackPress(_ event: NSEvent, perform: () -> Void) {
        pressing = true
        point(at: event)
        let pressed = feedback.alphaValue
        perform()
        pressing = false
        pointer = window.map { convert($0.mouseLocationOutsideOfEventStream, from: nil) }
        updateFeedback()
        if pressed > 0, feedback.alphaValue > 0, FrameClock.canAnimate(self) {
            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = pressed
            fade.toValue = feedback.alphaValue
            fade.duration = 0.14
            feedback.layer?.add(fade, forKey: "release")
        }
    }

    private func point(at event: NSEvent) {
        pointer = convert(event.locationInWindow, from: nil)
        updateFeedback()
    }

    private func updateFeedback() {
        feedback.layer?.removeAnimation(forKey: "release")
        guard feedback.superview != nil, isEnabled, let pointer, bounds.contains(pointer), segmentCount > 0 else {
            feedback.alphaValue = 0
            return
        }
        let width = bounds.width / CGFloat(segmentCount)
        let column = min(segmentCount - 1, Int(pointer.x / width))
        let index = userInterfaceLayoutDirection == .rightToLeft ? segmentCount - 1 - column : column
        guard isEnabled(forSegment: index) else {
            feedback.alphaValue = 0
            return
        }
        let diameter = min(bounds.height - 6, width - 2)
        let center = (CGFloat(column) + 0.5) * width
        feedback.frame = NSRect(
            x: center - diameter / 2, y: bounds.midY - diameter / 2,
            width: diameter, height: diameter)
        feedback.layer?.cornerRadius = diameter / 2
        let dark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        feedback.alphaValue = pressing ? (dark ? 0.30 : 0.17) : (dark ? 0.13 : 0.08)
    }
}
