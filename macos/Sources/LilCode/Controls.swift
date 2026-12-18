import AppKit

/// AppKit resolves these semantic colors for the window's current appearance,
/// accent, contrast and accessibility settings.
enum Ink {
    static let base = NSColor.windowBackgroundColor
    static let side = NSColor.underPageBackgroundColor
    static let raised = NSColor.controlBackgroundColor
    static let label = NSColor.labelColor
    static let body = NSColor.textColor
    static let soft = NSColor.secondaryLabelColor
    static let muted = NSColor.secondaryLabelColor
    static let line = NSColor.separatorColor
    static let selected = NSColor.selectedContentBackgroundColor
    static let accent = NSColor.controlAccentColor
    static let amber = NSColor.systemOrange
    static let mint = NSColor.systemGreen
}

@MainActor func label(
    _ text: String, _ size: CGFloat = 13, _ color: NSColor = Ink.label,
    _ weight: NSFont.Weight = .regular
) -> NSTextField {
    let field = NSTextField(labelWithString: text)
    field.font = .systemFont(ofSize: size, weight: weight)
    field.textColor = color
    field.lineBreakMode = .byTruncatingTail
    return field
}

extension NSView {
    func add(_ views: NSView...) { for view in views { addSubview(view) } }
    func place(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) {
        let rect = CGRect(x: x.rounded(), y: y.rounded(), width: max(0, w.rounded()), height: max(0, h.rounded()))
        if rect != frame { frame = rect }
    }
    func fadeIn() {
        guard window?.isVisible == true, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 0.3
        fade.toValue = 1
        fade.duration = 0.16
        layer?.add(fade, forKey: "reveal")
    }
}

class Surface: NSView {
    override var isFlipped: Bool { true }
    var fill: NSColor { didSet { needsDisplay = true } }

    init(_ fill: NSColor = .clear) {
        self.fill = fill
        super.init(frame: .zero)
        wantsLayer = true
    }
    required init?(coder: NSCoder) { nil }
    override func draw(_ dirtyRect: NSRect) {
        guard fill != .clear else { return }
        fill.setFill()
        bounds.intersection(dirtyRect).fill()
    }
}

@MainActor func scrollView(_ document: NSView) -> NSScrollView {
    let scroll = NSScrollView()
    scroll.drawsBackground = false
    scroll.hasVerticalScroller = true
    scroll.autohidesScrollers = true
    scroll.scrollerStyle = .overlay
    scroll.automaticallyAdjustsContentInsets = false
    scroll.documentView = document
    return scroll
}

/// Closure-based target/action convenience. AppKit owns drawing, interaction,
/// keyboard focus, accessibility and control metrics.
final class Tool: NSButton {
    var invoke: () -> Void = {}
    var icon: String { didSet { if oldValue != icon { updateImage() } } }
    var iconSize: CGFloat = 13 {
        didSet { symbolConfiguration = .init(pointSize: iconSize, weight: .regular) }
    }
    var fitted: CGFloat { ceil(fittingSize.width) }

    init(_ icon: String = "", _ text: String = "", tip: String? = nil) {
        self.icon = icon
        super.init(frame: .zero)
        title = text
        toolTip = tip ?? (text.isEmpty ? nil : text)
        target = self
        action = #selector(pressed)
        updateImage()
        setAccessibilityLabel(tip ?? text)
    }
    required init?(coder: NSCoder) { nil }

    @objc private func pressed() { invoke() }

    private func updateImage() {
        image = icon.isEmpty ? nil : NSImage(systemSymbolName: icon, accessibilityDescription: nil)
        imagePosition = image == nil ? .noImage : title.isEmpty ? .imageOnly : .imageLeading
    }

    func caption(_ name: String, accessibility: String? = nil) {
        if toolTip == title || toolTip == nil { toolTip = accessibility ?? name }
        if title != name {
            title = name
            updateImage()
        }
        setAccessibilityLabel(accessibility ?? name)
    }

    func choose(_ values: [String], current: String, select: @escaping (String) -> Void) {
        let menu = NSMenu()
        for value in values {
            let item = NSMenuItem(title: value, action: #selector(pick(_:)), keyEquivalent: "")
            item.target = self
            item.state = value == current ? .on : .off
            menu.addItem(item)
        }
        choice = select
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: isFlipped ? bounds.maxY + 4 : -4), in: self)
        choice = nil
    }
    private var choice: ((String) -> Void)?
    @objc private func pick(_ sender: NSMenuItem) { choice?(sender.title) }
}
