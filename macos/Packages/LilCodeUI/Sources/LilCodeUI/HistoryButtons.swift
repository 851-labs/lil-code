import AppKit

/// The same momentary control works in a toolbar and in an embedded example.
/// In a toolbar AppKit supplies the glass, divider, segment hovers and symbol scale.
public final class HistoryButtons: NSSegmentedControl {
    public var navigate: (Int) -> Void = { _ in }

    public init(_ label: String, back: String, forward: String) {
        super.init(frame: NSRect(x: 0, y: 0, width: 74, height: 36))
        segmentCount = 2
        trackingMode = .momentary
        segmentDistribution = .fillEqually
        if #available(macOS 26, *) { controlSize = .extraLarge } else { controlSize = .large }
        setAccessibilityLabel(label)
        setToolTip(back, forSegment: 0)
        setToolTip(forward, forSegment: 1)
        let size = NSImage.SymbolConfiguration(pointSize: NSFont.systemFontSize, weight: .medium, scale: .large)
        for (index, name) in ["chevron.backward", "chevron.forward"].enumerated() {
            let symbol = NSImage(systemSymbolName: name, accessibilityDescription: toolTip(forSegment: index))
            setImage(symbol?.withSymbolConfiguration(size), forSegment: index)
        }
        target = self
        action = #selector(pressed)
        update(back: false, forward: false)
    }
    public required init?(coder: NSCoder) { nil }

    /// Outside NSToolbar, AppKit gives a segmented control a standard solid
    /// bezel. Keep its native segment tracking and put one glass surface behind it.
    public func embeddedView() -> NSView {
        guard #available(macOS 26, *) else { return self }
        cell?.isBordered = false
        let glass = NSGlassEffectView(frame: bounds)
        glass.cornerRadius = bounds.height / 2
        let contents = NSView(frame: bounds)
        let divider = NSBox(frame: CGRect(x: bounds.midX - 0.5, y: 8, width: 1, height: bounds.height - 16))
        divider.boxType = .separator
        divider.setAccessibilityElement(false)
        contents.add(divider, self)
        glass.contentView = contents
        return glass
    }

    public func update(back: Bool, forward: Bool) {
        setEnabled(back, forSegment: 0)
        setEnabled(forward, forSegment: 1)
    }

    @objc private func pressed() {
        let index = selectedSegment
        guard index >= 0, isEnabled(forSegment: index) else { return }
        navigate(index == 0 ? -1 : 1)
    }
}
