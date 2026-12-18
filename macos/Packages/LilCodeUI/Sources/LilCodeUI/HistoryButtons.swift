import AppKit

/// A single native momentary control, with both arrows in the same glass surface.
public final class HistoryButtons: NSView {
    public let control = NSSegmentedControl()
    public var navigate: (Int) -> Void = { _ in }
    private let container: NSView

    public init(_ label: String, back: String, forward: String) {
        if #available(macOS 26, *) {
            let glass = NSGlassEffectView()
            glass.cornerRadius = 18
            glass.contentView = control
            control.cell?.isBordered = false
            container = glass
        } else {
            container = control
        }
        super.init(frame: NSRect(x: 0, y: 0, width: 74, height: 36))
        control.segmentCount = 2
        control.trackingMode = .momentary
        control.controlSize = .large
        control.segmentDistribution = .fillEqually
        control.setAccessibilityLabel(label)
        for (index, name) in ["chevron.backward", "chevron.forward"].enumerated() {
            let help = index == 0 ? back : forward
            control.setImage(NSImage(systemSymbolName: name, accessibilityDescription: help), forSegment: index)
            control.setToolTip(help, forSegment: index)
        }
        control.target = self
        control.action = #selector(pressed)
        update(back: false, forward: false)
        addSubview(container)
    }
    public required init?(coder: NSCoder) { nil }

    public func update(back: Bool, forward: Bool) {
        control.setEnabled(back, forSegment: 0)
        control.setEnabled(forward, forSegment: 1)
    }
    public override func layout() {
        super.layout()
        container.frame = bounds
    }
    @objc private func pressed() {
        let index = control.selectedSegment
        guard index >= 0, control.isEnabled(forSegment: index) else { return }
        navigate(index == 0 ? -1 : 1)
    }
}
