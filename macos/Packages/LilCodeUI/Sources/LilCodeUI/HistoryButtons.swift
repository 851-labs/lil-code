import AppKit

/// The same back and forward actions appear in Settings and embedded previews.
public final class HistoryButtons: ToolbarSegments {
    public static let width: CGFloat = 73
    private let separator = Surface(.labelColor.withAlphaComponent(0.24))
    override var divider: Surface? { separator }
    public var navigate: (Int) -> Void = { _ in }

    public init(_ label: String, back: String, forward: String) {
        super.init(label, items: [("chevron.backward", back), ("chevron.forward", forward)], width: Self.width)
        if #available(macOS 26, *) {
            // Larger cell sizes move both symbols toward the center seam.
            // Keep the toolbar symbol configuration and size the cell independently.
            controlSize = .regular
            separator.frame = NSRect(x: bounds.midX - 0.5, y: 8, width: 1, height: 20)
            separator.setAccessibilityElement(false)
        }
        onPress = { [weak self] in self?.navigate($0 == 0 ? -1 : 1) }
        update(back: false, forward: false)
    }
    public required init?(coder: NSCoder) { nil }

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
