import AppKit

extension NSSegmentedControl {
    /// Keep AppKit's segment tracking, help and accessibility. Outside a
    /// toolbar, the standard segmented bezel is opaque even on macOS 26.
    public func glassView() -> NSView { glassView(underlay: (self as? ToolbarSegments)?.feedback) }

    func glassView(underlay: NSView?) -> NSView {
        guard #available(macOS 26, *) else { return self }
        borderShape = .capsule
        cell?.isBordered = false
        let glass = NSGlassEffectView(frame: bounds)
        glass.cornerRadius = bounds.height / 2
        // NSGlassEffectView sizes its content using alignment insets.
        // Give the native control an exact hit frame inside a plain view.
        let contents = NSView(frame: bounds)
        frame = contents.bounds
        autoresizingMask = [.width, .height]
        if let underlay { contents.addSubview(underlay) }
        contents.addSubview(self)
        glass.contentView = contents
        return glass
    }
}

/// A single-choice picker with native tracking, keyboard focus and accessibility.
/// The selection tint also distinguishes the active item without relying on text color.
public final class GlassPicker: Surface {
    public var onChange: (Int) -> Void = { _ in }
    public var selectedIndex: Int { control.selectedSegment }

    private let control: NSSegmentedControl
    private let selection = Surface(.controlAccentColor.withAlphaComponent(0.14))
    private let track: NSView
    private let preferredSize: CGSize

    public init(_ labels: [String], selected: Int, name: String) {
        precondition(labels.indices.contains(selected))
        let segments = NSSegmentedControl(labels: labels, trackingMode: .selectOne, target: nil, action: nil)
        segments.segmentDistribution = .fillEqually
        segments.selectedSegment = selected
        segments.setAccessibilityLabel(name)
        control = segments
        if #available(macOS 26, *) {
            segments.controlSize = .large
            segments.segmentStyle = .capsule
            let font = segments.font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
            let widest = labels.map { ($0 as NSString).size(withAttributes: [.font: font]).width }.max() ?? 0
            let width = max(64, ceil(widest) + 28) * CGFloat(labels.count)
            preferredSize = CGSize(width: width, height: 34)
        } else {
            preferredSize = segments.fittingSize
        }
        segments.setFrameSize(preferredSize)
        track = segments.glassView(underlay: selection)
        super.init()
        selection.setAccessibilityElement(false)
        selection.layer?.cornerCurve = .continuous
        addSubview(track)
        control.target = self
        control.action = #selector(picked)
    }
    public required init?(coder: NSCoder) { nil }
    public override var intrinsicContentSize: NSSize { preferredSize }

    @objc private func picked() {
        guard selectedIndex >= 0 else { return }
        needsLayout = true
        onChange(selectedIndex)
    }

    public override func layout() {
        super.layout()
        track.frame = bounds
        guard selection.superview != nil else { return }
        let count = control.segmentCount
        let index = userInterfaceLayoutDirection == .rightToLeft ? count - selectedIndex - 1 : selectedIndex
        let width = bounds.width / CGFloat(count)
        selection.place(CGFloat(index) * width + 3, 3, width - 6, bounds.height - 6)
        selection.layer?.cornerRadius = selection.bounds.height / 2
    }
}
