import AppKit
import LilCodeUI

/// The disclosure spans a project row. Keep its context menu reachable
/// from the title, the chevron and the action buttons alike.
private final class SidebarButton: NSButton {
    override func menu(for event: NSEvent) -> NSMenu? {
        enclosingScrollView?.documentView?.menu(for: event)
    }
}

/// AppKit provides scrolling, keyboard selection and cell reuse. The row
/// chooses its inset, disclosure, secondary line and contextual buttons.
final class SidebarCell: NSTableCellView {
    enum Action { case toggle, add, pin, archive }

    static let reuseID = NSUserInterfaceItemIdentifier("ThreadRow")
    private let highlight = NSView()
    private let icon = NSImageView()
    private let name = NSTextField(labelWithString: "")
    private let subtitle = NSTextField(labelWithString: "")
    private let time = NSTextField(labelWithString: "")
    private let host = NSImageView()
    private let toggle = SidebarButton()
    private let chevron = NSImageView()
    private let first = SidebarButton()
    private let last = SidebarButton()
    private var tracking: NSTrackingArea?
    private var action: (Action) -> Void = { _ in }
    private var row = SidebarRow(item: .newThread, title: "")
    private var selected = false
    private(set) var hovered = false
    override var isFlipped: Bool { true }

    init() {
        super.init(frame: .zero)
        identifier = Self.reuseID
        wantsLayer = true
        highlight.wantsLayer = true
        highlight.layer?.cornerCurve = .continuous
        highlight.layer?.cornerRadius = 8
        name.lineBreakMode = .byTruncatingTail
        name.maximumNumberOfLines = 1
        subtitle.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        subtitle.textColor = .secondaryLabelColor
        subtitle.lineBreakMode = .byTruncatingTail
        time.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        time.textColor = .secondaryLabelColor
        time.alignment = .right
        host.contentTintColor = .secondaryLabelColor
        chevron.contentTintColor = .secondaryLabelColor
        for image in [icon, host, chevron] { image.setAccessibilityElement(false) }
        for button in [toggle, first, last] {
            button.title = ""
            button.isBordered = false
            button.target = self
            button.imagePosition = .imageOnly
            button.contentTintColor = .secondaryLabelColor
        }
        toggle.isTransparent = true
        toggle.action = #selector(toggleGroup)
        first.action = #selector(doFirstAction)
        last.action = #selector(doLastAction)
        add(highlight, icon, name, subtitle, time, host, chevron, toggle, first, last)
        textField = name
        imageView = icon
    }
    required init?(coder: NSCoder) { nil }

    func configure(_ row: SidebarRow, selected: Bool, action: @escaping (Action) -> Void) {
        self.row = row
        self.action = action
        name.stringValue = row.title
        name.font =
            row.isHeading
            ? .systemFont(ofSize: NSFont.smallSystemFontSize, weight: .semibold)
            : .systemFont(ofSize: NSFont.systemFontSize)
        name.textColor = row.isHeading || row.archived ? .secondaryLabelColor : .labelColor
        subtitle.stringValue =
            row.subtitle.isEmpty || row.detail.isEmpty
            ? row.subtitle : row.subtitle + " · " + row.detail
        subtitle.isHidden = row.subtitle.isEmpty
        time.stringValue = row.detail
        host.image = row.host.flatMap { symbol($0.symbol, size: 12) }
        host.toolTip = row.host?.rawValue
        toolTip = row.help
        setAccessibilityLabel(row.help)
        toggle.isHidden = true
        for button in [toggle, first, last] { button.toolTip = nil }
        first.image = nil
        last.image = nil
        var actions: [NSAccessibilityCustomAction] = []
        func button(_ control: NSButton, _ image: String, _ label: String, _ operation: Action) {
            control.image = symbol(image, size: 12)
            control.toolTip = label
            control.setAccessibilityLabel(label)
            actions.append(
                NSAccessibilityCustomAction(name: label) { [weak self] in
                    self?.action(operation)
                    return true
                })
        }
        switch row.item {
        case .group(let group):
            toggle.isHidden = false
            toggle.toolTip = row.help
            toggle.setAccessibilityLabel(row.help)
            toggle.setAccessibilityExpanded(row.expanded)
            if group == .main {
                button(first, "plus", "New Section…", .add)
            } else if !group.isSection {
                button(last, "square.and.pencil", "New thread in " + row.title, .add)
            }
        case .thread:
            if row.archived {
                button(last, "arrow.uturn.backward", "Restore " + row.title, .archive)
            } else {
                button(first, row.pinned ? "pin.slash" : "pin", (row.pinned ? "Unpin " : "Pin ") + row.title, .pin)
                if row.canArchive { button(last, "archivebox", "Archive " + row.title, .archive) }
            }
        case .newThread: break
        }
        setAccessibilityCustomActions(actions)
        self.selected = selected
        setAccessibilitySelected(selected)
        updateAppearance()
        updateHoverFromPointer()
    }

    private func symbol(_ name: String, size: CGFloat) -> NSImage? {
        NSImage(systemSymbolName: name, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: size, weight: .regular))
    }

    @objc private func toggleGroup() { action(.toggle) }
    @objc private func doFirstAction() { action(row.isHeading ? .add : .pin) }
    @objc private func doLastAction() {
        if case .thread = row.item { action(.archive) } else { action(.add) }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(
            rect: .zero, options: [.activeInKeyWindow, .mouseEnteredAndExited, .inVisibleRect],
            owner: self, userInfo: nil)
        addTrackingArea(area)
        tracking = area
        updateHoverFromPointer()
    }
    private func updateHoverFromPointer() {
        guard let window, window.isKeyWindow else {
            setHovered(false)
            return
        }
        let point = convert(window.mouseLocationOutsideOfEventStream, from: nil)
        setHovered(visibleRect.intersection(bounds).contains(point))
    }
    override func mouseEntered(with event: NSEvent) { setHovered(true) }
    override func mouseExited(with event: NSEvent) { setHovered(false) }
    func setHovered(_ value: Bool) {
        guard value != hovered else { return }
        hovered = value
        updateAppearance()
    }
    func setSelected(_ value: Bool) {
        guard selected != value else { return }
        selected = value
        setAccessibilitySelected(value)
        updateHighlight()
    }
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateHighlight()
    }

    private func updateHighlight() {
        let color: NSColor
        if selected {
            color = .unemphasizedSelectedContentBackgroundColor
        } else if hovered && !row.isHeading {
            color = .quaternaryLabelColor
        } else {
            color = .clear
        }
        highlight.layer?.backgroundColor = color.cgColor
    }

    private func updateAppearance() {
        updateHighlight()
        let arrow = row.expanded ? "chevron.down" : "chevron.right"
        let disclosure = hovered && !toggle.isHidden && !row.isHeading
        let glyph = disclosure ? arrow : row.symbol
        icon.image = glyph.isEmpty ? nil : symbol(glyph, size: disclosure ? 10 : row.status == .unread ? 7 : 13)
        icon.contentTintColor =
            switch row.status {
            case .streaming, .unread: .controlAccentColor
            case .approval: .systemOrange
            case .failure: .systemRed
            default: .secondaryLabelColor
            }
        chevron.isHidden = !row.isHeading || !hovered
        chevron.image = chevron.isHidden ? nil : symbol(arrow, size: 11)
        first.isHidden = first.image == nil || !hovered
        last.isHidden = last.image == nil || !hovered
        let showActions = !first.isHidden || !last.isHidden
        time.isHidden = showActions || row.detail.isEmpty || !row.subtitle.isEmpty
        host.isHidden = showActions || row.host == nil
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        let y = row.isHeading ? h - 12 : h / 2
        let x: CGFloat = row.indented ? 28 : 20
        highlight.place(10, 0, w - 20, h - 1)
        icon.place(x, y - 9, 18, 18)
        var end = w - 20
        if !chevron.isHidden {
            chevron.place(end - 16, y - 8, 16, 16)
            end -= 22
        }
        for control in [last, first] where !control.isHidden {
            control.place(end - 20, y - 11, 22, 22)
            end -= 24
        }
        if !toggle.isHidden { toggle.place(10, 0, w - 20, h) }
        if !host.isHidden {
            host.place(end - 16, y - 8, 16, 16)
            end -= 23
        }
        let start = row.isHeading ? 22 : x + 25
        // Age is always available in the tooltip. Preserve the title when a
        // narrow row can't accommodate both the host and the timestamp.
        let width = ceil(time.fittingSize.width)
        let room = end - start - width - 7
        time.isHidden =
            row.detail.isEmpty || !row.subtitle.isEmpty || !first.isHidden || !last.isHidden
            || (!host.isHidden && name.intrinsicContentSize.width > room)
        if !time.isHidden {
            time.place(end - width, y - 8, width, 16)
            end -= width + 7
        }
        let titleHeight = name.fittingSize.height
        name.place(start, row.subtitle.isEmpty ? y - titleHeight / 2 : 4, end - start, titleHeight)
        subtitle.place(start, 22, end - start, 15)
    }
}
