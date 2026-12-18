import AppKit

@MainActor
enum Chrome {
    static func symbol(_ name: String, _ points: CGFloat, weight: NSFont.Weight = .regular) -> NSImage? {
        let config = NSImage.SymbolConfiguration(pointSize: points, weight: weight)
        return NSImage(systemSymbolName: name, accessibilityDescription: nil)?.withSymbolConfiguration(config)
    }

    static func label(
        _ text: String, _ size: CGFloat = NSFont.systemFontSize, color: NSColor = .labelColor,
        weight: NSFont.Weight = .regular
    ) -> NSTextField {
        let view = NSTextField(labelWithString: text)
        view.font = .systemFont(ofSize: size, weight: weight)
        view.textColor = color
        view.lineBreakMode = .byTruncatingTail
        return view
    }

    static func separator() -> NSBox {
        let box = NSBox()
        box.boxType = .separator
        return box
    }

    static func windowBackground() -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .windowBackground
        view.blendingMode = .withinWindow
        return view
    }
}

extension NSView {
    func mount(_ children: NSView...) { children.forEach(addSubview) }

    func at(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat) {
        let rect = NSRect(
            x: x.rounded(), y: y.rounded(), width: max(0, width.rounded()), height: max(0, height.rounded()))
        if frame != rect { frame = rect }
    }
}

class Panel: NSView {
    override var isFlipped: Bool { true }
    init() {
        super.init(frame: .zero)
        wantsLayer = true
    }
    required init?(coder: NSCoder) { nil }
}
