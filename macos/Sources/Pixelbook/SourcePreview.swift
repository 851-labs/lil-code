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
    private(set) var expanded = false
    var onToggle: () -> Void = {}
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
        toggle.toolTip = nil
        toggle.setAccessibilityExpanded(expanded)
        example.text.isHidden = !expanded
        excerpt.isHidden = expanded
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
        let height = expanded ? example.height(for: textWidth) : 113
        let total = textTop + height + (expanded ? 55 : 0)
        // Keep one more line laid out below the edge. TextKit can draw
        // through a partial baseline and the card does the clipping.
        clip.place(inset, textTop, textWidth, height)
        example.text.place(0, 0, textWidth, height + (expanded ? 0 : 25))
        if !expanded {
            excerpt.frame = clip.bounds
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            fade.frame = clip.bounds
            CATransaction.commit()
        }
        let buttonWidth = max(100, toggle.fitted)
        toggle.place(floor((width - buttonWidth) / 2), total - 42, buttonWidth, 28)
        return total + 1
    }
}
