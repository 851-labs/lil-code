import AppKit
import LilCodeClient
import LilCodeUI

/// Expand in the page, keeping the running control and its state in place.
final class SourcePreview: Surface {
    let example: SwiftExample
    let toggle = Tool("", "Show code")
    let copyButton = Tool("doc.on.doc", tip: "Copy Swift code")
    private(set) var expanded = false
    var onToggle: () -> Void = {}
    private let clip = Surface()
    private let fade = CAGradientLayer()
    private var confirmation: Task<Void, Never>?

    init(_ source: String, name: String) {
        example = SwiftExample(source)
        super.init()
        add(clip, copyButton, toggle)
        clip.addSubview(example.text)
        clip.layer?.masksToBounds = true
        fade.startPoint = CGPoint(x: 0.5, y: 0)
        fade.endPoint = CGPoint(x: 0.5, y: 1)
        fade.colors = [NSColor.black.cgColor, NSColor.black.cgColor, NSColor.clear.cgColor]
        fade.locations = [0, 0.28, 0.88]
        example.text.setAccessibilityLabel(name.isEmpty ? "Swift example" : "Swift example for \(name)")
        example.text.toolTip = "Swift · AppKit and LilCodeUI"
        if #available(macOS 26, *) { toggle.borderShape = .capsule }
        toggle.invoke = { [weak self] in self?.toggleCode() }
        copyButton.bezelStyle = .accessoryBarAction
        copyButton.showsBorderOnlyWhileMouseInside = true
        copyButton.invoke = { [weak self] in self?.copy(to: .general) }
        updateDisclosure()
    }
    required init?(coder: NSCoder) { nil }

    private func toggleCode() {
        expanded.toggle()
        updateDisclosure()
        let scroll = enclosingScrollView
        onToggle()
        // When collapsing a long example, keep the disclosure within reach.
        if !expanded {
            scroll?.superview?.layoutSubtreeIfNeeded()
            toggle.scrollToVisible(toggle.bounds.insetBy(dx: -8, dy: -8))
        }
    }

    private func updateDisclosure() {
        toggle.caption(expanded ? "Hide code" : "Show code")
        toggle.setAccessibilityExpanded(expanded)
        clip.layer?.mask = expanded ? nil : fade
        example.text.isSelectable = expanded
        example.text.setAccessibilityElement(expanded)
    }

    func copy(to pasteboard: NSPasteboard) {
        pasteboard.clearContents()
        guard pasteboard.setString(example.text.string, forType: .string) else { return }
        confirmation?.cancel()
        copyButton.icon = "checkmark"
        copyButton.toolTip = "Copied"
        NSAccessibility.post(
            element: copyButton, notification: .announcementRequested,
            userInfo: [
                .announcement: "Swift code copied", .priority: NSAccessibilityPriorityLevel.medium.rawValue,
            ])
        confirmation = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(1300))
            guard !Task.isCancelled else { return }
            self?.copyButton.icon = "doc.on.doc"
            self?.copyButton.toolTip = "Copy Swift code"
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        // Keep the two top corners square against the live part of the example.
        NSGraphicsContext.saveGraphicsState()
        NSBezierPath(
            roundedRect: bounds.insetBy(dx: 0, dy: -6).offsetBy(dx: 0, dy: -6),
            xRadius: 11, yRadius: 11
        ).addClip()
        NSColor.labelColor.withAlphaComponent(0.035).setFill()
        bounds.fill()
        NSColor.separatorColor.setFill()
        CGRect(x: 0, y: 0, width: bounds.width, height: 1).fill()
        NSGraphicsContext.restoreGraphicsState()
    }

    func arrange(width: CGFloat) -> CGFloat {
        let inset: CGFloat = width < 500 ? 12 : 18
        let textWidth = max(1, width - inset - 48)
        let height = expanded ? example.height(for: textWidth) : 88
        let total = expanded ? height + 70 : 112
        clip.place(inset, 14, textWidth, height)
        example.text.place(0, 0, textWidth, height)
        if !expanded {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            fade.frame = clip.bounds
            CATransaction.commit()
        }
        copyButton.place(width - 40, 8, 30, 30)
        let buttonWidth = max(100, toggle.fitted)
        toggle.place(floor((width - buttonWidth) / 2), total - 42, buttonWidth, 28)
        return total
    }
}
