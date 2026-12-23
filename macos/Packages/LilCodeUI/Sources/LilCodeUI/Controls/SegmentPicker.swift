import AppKit

/// A native single-selection control. AppKit sizes, draws and animates the
/// selection, including its response to dragging between segments.
public final class SegmentPicker: NSSegmentedControl {
    public var onChange: (Int) -> Void = { _ in }

    public init(_ labels: [String], selected: Int, name: String) {
        precondition(labels.indices.contains(selected))
        super.init(frame: .zero)
        trackingMode = .selectOne
        controlSize = .large
        #if compiler(>=6.4)
            if #available(macOS 27, *) { role = .tabs }
        #endif
        segmentCount = labels.count
        for (index, title) in labels.enumerated() {
            setLabel(title, forSegment: index)
        }
        selectedSegment = selected
        setAccessibilityLabel(name)
        target = self
        action = #selector(picked)
    }
    public required init?(coder: NSCoder) { nil }

    @objc private func picked() {
        guard selectedSegment >= 0 else { return }
        onChange(selectedSegment)
    }
}
