import AppKit

/// The same back and forward actions appear in Settings and embedded previews.
public final class HistoryButtons: ToolbarSegments {
    public var navigate: (Int) -> Void = { _ in }

    public init(_ label: String, back: String, forward: String) {
        super.init(label, items: [("chevron.backward", back), ("chevron.forward", forward)], width: 74)
        onPress = { [weak self] in self?.navigate($0 == 0 ? -1 : 1) }
        update(back: false, forward: false)
    }
    public required init?(coder: NSCoder) { nil }

    public func update(back: Bool, forward: Bool) {
        setEnabled(back, forSegment: 0)
        setEnabled(forward, forSegment: 1)
    }
}
