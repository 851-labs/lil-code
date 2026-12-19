import AppKit
import LilCodeUI

/// One native control for the entire disclosure. Keep the arrow next to its
/// caption and reserve its width even when it disappears on mouse exit.
final class DisclosureButton: NSButton, HoverTracking {
    let caption = label("", 14, .secondaryLabelColor)
    var linkWidth: CGFloat = 0 { didSet { if oldValue != linkWidth { needsLayout = true } } }
    private let glyph = NSImageView()
    private let chevron = NSImageView()
    private var tracking: NSTrackingArea?
    private var hovered = false
    private var expanded: Bool?
    private var hasIcon = false
    var invoke: () -> Void = {}

    init() {
        super.init(frame: .zero)
        title = ""
        isBordered = false
        target = self
        action = #selector(activate)
        setAccessibilityElement(true)
        for view in [glyph, chevron] {
            view.contentTintColor = .secondaryLabelColor
            view.setAccessibilityElement(false)
        }
        glyph.symbolConfiguration = .init(pointSize: 13, weight: .regular)
        chevron.symbolConfiguration = .init(pointSize: 10, weight: .medium)
        caption.setAccessibilityElement(false)
        add(glyph, caption, chevron)
    }
    required init?(coder: NSCoder) { nil }

    override var acceptsFirstResponder: Bool { expanded != nil }

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard !isHidden, frame.contains(point) else { return nil }
        return self
    }

    func show(_ title: String, symbol: String?, expanded: Bool?) {
        self.expanded = expanded
        isEnabled = expanded != nil
        hasIcon = symbol != nil
        setAccessibilityRole(expanded == nil ? .staticText : .button)
        setAccessibilityLabel(title)
        if let expanded { setAccessibilityExpanded(expanded) }
        toolTip = title
        caption.stringValue = title.split(whereSeparator: \.isNewline).joined(separator: " ")
        glyph.image = symbol.flatMap { NSImage(systemSymbolName: $0, accessibilityDescription: nil) }
        glyph.isHidden = !hasIcon
        chevron.image = NSImage(
            systemSymbolName: expanded == true ? "chevron.down" : "chevron.right", accessibilityDescription: nil)
        reveal()
        needsLayout = true
    }

    @objc private func activate() { if expanded != nil { invoke() } }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 36 || event.keyCode == 76 || event.keyCode == 49 {
            performClick(nil)
        } else {
            super.keyDown(with: event)
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(
            rect: .zero, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) {
        hovered = receivesHover(at: event.locationInWindow)
        reveal()
    }
    override func mouseExited(with event: NSEvent) { cancelHover() }
    func cancelHover() {
        guard hovered else { return }
        hovered = false
        reveal()
    }
    override func becomeFirstResponder() -> Bool {
        let accepted = super.becomeFirstResponder()
        if accepted { chevron.isHidden = expanded == nil }
        return accepted
    }

    override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()
        if resigned { reveal() }
        return resigned
    }

    private func reveal() {
        chevron.isHidden =
            expanded == nil || (hasIcon && expanded != true && !hovered && window?.firstResponder !== self)
    }

    override func layout() {
        super.layout()
        let x: CGFloat = hasIcon ? 24 : 0
        let w = min(ceil(caption.intrinsicContentSize.width) + 7, bounds.width - x - (expanded == nil ? 0 : 18))
        glyph.place(0, bounds.midY - 8, 16, 16)
        caption.place(x - 2, bounds.midY - 9, w, 19)
        chevron.place(min(bounds.width - 13, x + w + linkWidth), bounds.midY - 6, 12, 12)
    }
}

final class ToolRow: Surface {
    let header = DisclosureButton()
    let file = NSButton()
    private(set) var line: TranscriptNode.Line?
    private var expanded: Bool?
    private var linked: String?
    var openFile: () -> Void = {}

    init() {
        super.init()
        file.isBordered = false
        file.title = ""
        file.alignment = .left
        file.lineBreakMode = .byTruncatingMiddle
        file.target = self
        file.action = #selector(open)
        file.setAccessibilityRole(.link)
        add(header, file)
    }
    required init?(coder: NSCoder) { nil }

    @objc private func open() { openFile() }

    func show(_ line: TranscriptNode.Line, expanded: Bool?, available: Bool) {
        let path = available ? line.file : nil
        guard self.line != line || self.expanded != expanded || linked != path else { return }
        self.line = line
        self.expanded = expanded
        linked = path
        let name = path.map { ($0 as NSString).lastPathComponent } ?? ""
        let link = !name.isEmpty && line.title == "Read " + name
        header.show(link ? "Read" : line.title, symbol: line.symbol, expanded: expanded)
        header.setAccessibilityLabel(line.title)
        header.toolTip = line.title
        file.isHidden = !link
        if link {
            file.attributedTitle = NSAttributedString(
                string: name,
                attributes: [
                    .font: NSFont.systemFont(ofSize: 14), .foregroundColor: NSColor.secondaryLabelColor,
                    .underlineStyle: NSUnderlineStyle.single.union(.patternDot).rawValue,
                    .underlineColor: NSColor.tertiaryLabelColor,
                ])
            file.toolTip = path
            file.setAccessibilityLabel("Open " + name)
        }
        needsLayout = true
        needsDisplay = true
    }

    override func layout() {
        super.layout()
        let x: CGFloat = line?.child == true ? 24 : 0
        let prefix = ("Read " as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: 14)]).width
        let fileX = x + 24 + prefix
        let fileWidth = min(file.attributedTitle.size().width + 3, bounds.width - fileX - 18)
        file.place(fileX, bounds.midY - 11, fileWidth, 22)
        header.linkWidth = file.isHidden ? 0 : fileWidth
        header.place(x, 0, bounds.width - x, bounds.height)
    }

    override func draw(_ dirtyRect: NSRect) {
        if line?.child == true { drawToolRule(height: bounds.height) }
    }
}

@MainActor
func drawToolRule(height: CGFloat) {
    NSColor.separatorColor.setFill()
    NSRect(x: 8, y: 0, width: 1, height: height).fill()
}

final class ToolDetail: Surface {
    let text = Reading()

    init() {
        super.init()
        addSubview(text)
    }
    required init?(coder: NSCoder) { nil }

    func arrange(_ value: String, child: Bool, width: CGFloat) -> CGFloat {
        if !text.string.utf8.elementsEqual(value.utf8) {
            text.display(Typeset.text(value, mono: true, color: .secondaryLabelColor))
        }
        let x: CGFloat = child ? 48 : 24
        let h = max(20, text.measure(width: width - x))
        text.place(x, 3, width - x, h)
        return h + 9
    }

    override func draw(_ dirtyRect: NSRect) { drawToolRule(height: bounds.height) }
}
