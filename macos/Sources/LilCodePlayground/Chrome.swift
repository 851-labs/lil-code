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
