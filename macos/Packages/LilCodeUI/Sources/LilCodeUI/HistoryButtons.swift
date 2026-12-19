import AppKit

/// The same back and forward actions appear in Settings and embedded previews.
public final class HistoryButtons: ToolbarSegments {
    public static let width: CGFloat = 73
    private let separator = Surface(
        NSColor(name: nil) { _ in .labelColor.withAlphaComponent(0.24) })
    override var divider: Surface? { separator }
    public var navigate: (Int) -> Void = { _ in }

    public init(_ label: String, back: String, forward: String) {
        super.init(label, items: [("chevron.backward", back), ("chevron.forward", forward)], width: Self.width)
        if #available(macOS 26, *) {
            controlSize = .regular
            segmentStyle = .roundRect
            alignChevrons()
            separator.frame = NSRect(x: bounds.midX - 0.5, y: 8, width: 1, height: 20)
            separator.setAccessibilityElement(false)
        }
        onPress = { [weak self] in self?.navigate($0 == 0 ? -1 : 1) }
        update(back: false, forward: false)
    }
    public required init?(coder: NSCoder) { nil }

    // The automatic bezel aligns symbols to different text baselines in
    // a toolbar and a content view. Give each SF Symbol an 18-point canvas
    // so both hosts center its ink at (18, 18) or (55, 18) in the capsule.
    private func alignChevrons() {
        for index in 0..<segmentCount {
            guard let symbol = image(forSegment: index) else { continue }
            let left = (index == 0) == (userInterfaceLayoutDirection == .leftToRight)
            let inset: CGFloat = left ? 1 : -0.5
            let image = NSImage(size: NSSize(width: 18, height: 18), flipped: false) { rect in
                let size = symbol.size
                let origin = NSPoint(
                    x: rect.midX - size.width / 2 + inset, y: rect.midY - size.height / 2 + 0.5)
                symbol.draw(in: NSRect(origin: origin, size: size))
                return true
            }
            image.accessibilityDescription = symbol.accessibilityDescription
            setImage(image, forSegment: index)
            setImageScaling(.scaleNone, forSegment: index)
        }
    }

    // The two 36-point buttons share a one-point separator at rest. On
    // hover the highlight has four points of padding at the outside edge.
    override func feedbackFrame(column: Int, width: CGFloat) -> CGRect {
        let inset: CGFloat = 4
        let w: CGFloat = 30
        return CGRect(
            x: column == 0 ? inset : bounds.maxX - inset - w, y: inset,
            width: w, height: bounds.height - 2 * inset)
    }

    public func update(back: Bool, forward: Bool) {
        setEnabled(back, forSegment: 0)
        setEnabled(forward, forSegment: 1)
    }
}
