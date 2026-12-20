import AppKit
import LilCodeClient
import LilCodeUI

/// Expand in the page, keeping the running control and its state in place.
final class SourcePreview: Surface {
    let example: SwiftExample
    let toggle = Tool("", "Show code")
    let copyButton = Tool.circular("doc.on.doc", tip: "Copy Swift code")
    let excerpt: CodeExcerpt
    private let reset: Tool?
    private let language = Chrome.label("Swift", 12, color: .secondaryLabelColor, weight: .medium)
    private let barHeight: CGFloat = 46
    private let excerptHeight: CGFloat = 113
    private let footerHeight: CGFloat = 55
    let reveal = PanelMotion()
    private var travel: CGFloat = 1
    private var progress: CGFloat { reveal.value.y / travel }
    private var followButton = false
    private(set) var expanded = false
    var onHeightChange: () -> Void = {}
    private let clip = Surface()
    private let fade = CAGradientLayer()
    private var confirmation: Task<Void, Never>?

    init(_ source: String, name: String, reset: Tool?) {
        example = SwiftExample(source)
        excerpt = CodeExcerpt(example.text)
        self.reset = reset
        super.init()
        add(language, clip, toggle)
        if let reset { addSubview(reset) }
        addSubview(copyButton)
        layer?.cornerRadius = 11
        layer?.maskedCorners = [.layerMinXMaxYCorner, .layerMaxXMaxYCorner]
        layer?.masksToBounds = true
        clip.add(example.text, excerpt)
        clip.layer?.masksToBounds = true
        fade.startPoint = CGPoint(x: 0.5, y: 0)
        fade.endPoint = CGPoint(x: 0.5, y: 1)
        // Let the first lines read at full contrast. By the final few
        // pixels, even bright syntax colors should disappear into the card.
        fade.colors = [1, 1, 0.97, 0.73, 0.36, 0.07, 0].map { NSColor.black.withAlphaComponent($0).cgColor }
        fade.locations = [0, 0.4, 0.54, 0.69, 0.82, 0.93, 0.98]
        example.text.setAccessibilityLabel(name.isEmpty ? "Swift example" : "Swift example for \(name)")
        example.text.toolTip = "Swift · AppKit and LilCodeUI"
        if #available(macOS 26, *) {
            toggle.bezelStyle = .glass
            toggle.borderShape = .capsule
        }
        toggle.invoke = { [weak self] in self?.toggleCode() }
        copyButton.invoke = { [weak self] in self?.copy(to: .general) }
        reveal.changed = { [weak self] in self?.revealChanged() }
        updateDisclosure()
        updateVisibility()
    }
    required init?(coder: NSCoder) { nil }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil {
            followButton = false
            reveal.finish()
        }
        super.viewWillMove(toWindow: newWindow)
    }

    private func toggleCode() {
        expanded.toggle()
        followButton = !expanded && toggle.visibleRect.intersects(toggle.bounds)
        if expanded && progress == 0 {
            // Use the same display clock as the sidebar. Preserve the travel
            // across reversals so a resize can reflow the text independently.
            travel = example.height(for: max(1, clip.bounds.width)) + footerHeight
        }
        updateDisclosure()
        reveal.move(to: CGPoint(x: 0, y: expanded ? travel : 0), in: self, animated: true)
    }

    private func revealChanged() {
        updateVisibility()
        onHeightChange()
        // Collapse long examples without losing the button above the viewport.
        if followButton {
            enclosingScrollView?.superview?.layoutSubtreeIfNeeded()
            toggle.scrollToVisible(toggle.bounds.insetBy(dx: -8, dy: -8))
            if progress == 0 { followButton = false }
        }
    }

    private func updateDisclosure() {
        toggle.caption(expanded ? "Hide code" : "Show code")
        toggle.toolTip = nil
        toggle.setAccessibilityExpanded(expanded)
    }

    private func updateVisibility() {
        let complete = progress == 1
        example.text.isHidden = progress == 0
        example.text.isSelectable = complete
        example.text.setAccessibilityElement(complete)
        if complete { clip.layer?.mask = nil } else if clip.layer?.mask == nil { clip.layer?.mask = fade }
        let sharpness = min(1, progress * 2)
        example.text.alphaValue = sharpness
        excerpt.alphaValue = 1 - sharpness
        excerpt.isHidden = sharpness == 1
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
        let content = CGRect(x: 0, y: barHeight, width: bounds.width, height: bounds.height - barHeight)
        NSColor.labelColor.withAlphaComponent(0.035).setFill()
        content.fill()
        NSColor.separatorColor.setFill()
        for y in [0, barHeight] {
            CGRect(x: 0, y: y, width: bounds.width, height: 1).fill()
        }
    }

    func arrange(width: CGFloat) -> CGFloat {
        let inset: CGFloat = width < 500 ? 12 : 18
        language.place(inset, 13, width - 110, 20)
        reset?.place(width - 82, 6, 34, 34)
        copyButton.place(width - 42, 6, 34, 34)
        let textWidth = max(1, width - 2 * inset)
        let textTop = barHeight + 14
        let full = progress == 0 ? excerptHeight + 25 : example.height(for: textWidth)
        let height = excerptHeight + ((full - excerptHeight) * progress).rounded()
        let total = textTop + height + (footerHeight * progress).rounded()
        // Clip the full-size TextKit view. The blurred excerpt never changes
        // size during a disclosure, so its cached image can be reused.
        clip.place(inset, textTop, textWidth, height)
        example.text.place(0, 0, textWidth, full)
        excerpt.place(0, 0, textWidth, excerptHeight)
        if progress < 1 {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            // Keep the fade near the bottom as the button moves into its footer.
            let end = height + excerptHeight * 0.6 * progress * progress * progress
            fade.frame = CGRect(x: 0, y: 0, width: textWidth, height: end)
            fade.startPoint = CGPoint(x: 0.5, y: 1 - excerptHeight / end)
            CATransaction.commit()
        }
        let buttonWidth = max(100, toggle.fitted)
        toggle.place(floor((width - buttonWidth) / 2), total - 42, buttonWidth, 28)
        return total + 1
    }
}
