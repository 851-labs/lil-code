import AppKit

extension ToolbarSegments {
    /// Keep AppKit's segment tracking, help and accessibility. Outside a
    /// toolbar, the standard segmented bezel is opaque even on macOS 26.
    public func glassView() -> NSView {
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
        if let divider { contents.addSubview(divider) }
        contents.addSubview(feedback)
        contents.addSubview(self)
        glass.contentView = contents
        return glass
    }
}
