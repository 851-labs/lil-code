import AppKit
import LilCodeUI

/// Availability here means a local installation, never proof of a valid sign-in.
/// Account checks run only after an explicit click on a subscription.
package final class WelcomeView: Surface {
    package enum Provider: String, CaseIterable, Sendable {
        case codex, claude
    }

    package static let size = NSSize(width: 500, height: 500)
    package var onChoose: (Provider) -> Void = { _ in }
    package var onSetup: (Provider) -> Void = { _ in }
    package var onMoreOptions: () -> Void = {}

    private let material = NSVisualEffectView()
    private let artwork = WelcomeArt()
    private let heading = label("Welcome to Lil Code", 30, .labelColor, .bold)
    private let detail = label("Start a conversation. Add a project anytime.", 15, .secondaryLabelColor)
    private let codexButton = SubscriptionButton(.codex)
    private let claudeButton = SubscriptionButton(.claude)
    package let more: NSButton = WelcomeButton(title: "More Options…", target: nil, action: nil)
    private let spinner = NSProgressIndicator()
    private let warning = NSImageView()
    let status = NSTextField(wrappingLabelWithString: "")
    private var available = Set<Provider>()
    private var chosen: SubscriptionButton?

    package var codex: NSButton { codexButton }
    package var claude: NSButton { claudeButton }
    package var initialFirstResponder: NSButton { available == [.claude] ? claude : codex }

    package init() {
        super.init()
        frame.size = Self.size
        material.material = .windowBackground
        material.blendingMode = .behindWindow
        material.state = .active
        heading.alignment = .center
        detail.alignment = .center
        status.font = .systemFont(ofSize: 12)
        status.alignment = .center
        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false
        warning.image = NSImage(systemSymbolName: "exclamationmark.triangle.fill", accessibilityDescription: nil)
        warning.contentTintColor = .systemOrange
        warning.setAccessibilityElement(false)
        more.isBordered = false
        more.font = .systemFont(ofSize: 13, weight: .medium)
        more.contentTintColor = .linkColor
        more.setAccessibilityHelp("Find a provider app or use a separately billed API key.")
        add(material, artwork, heading, detail, codex, claude, more, spinner, warning, status)
        for button in [codex, claude, more] {
            button.target = self
            button.action = #selector(activate)
        }
        codex.nextKeyView = claude
        claude.nextKeyView = more
        more.nextKeyView = codex
        render(available: [])
    }

    package required init?(coder: NSCoder) { nil }

    package func animateIn() {
        layoutSubtreeIfNeeded()
        artwork.animateIn()
    }

    @objc private func activate(_ button: NSButton) {
        guard button.isEnabled else { return }
        guard let button = button as? SubscriptionButton else {
            onMoreOptions()
            return
        }
        guard available.contains(button.provider) else {
            onSetup(button.provider)
            return
        }
        chosen = button
        onChoose(button.provider)
        // Building the editor can take most of the short exit. Start the
        // clock only once the editor has been ordered and can take input.
        if chosen === button && !button.isEnabled { artwork.connect(true) }
    }

    package func render(available: Set<Provider>, busy: String? = nil, error: String? = nil) {
        self.available = available
        for button in [codexButton, claudeButton] {
            button.configure(installed: available.contains(button.provider))
            button.isEnabled = busy == nil
        }
        more.isEnabled = busy == nil
        if busy != nil {
            spinner.startAnimation(nil)
        } else {
            artwork.connect(false)
            spinner.stopAnimation(nil)
            if let chosen, let window, window.firstResponder === window {
                window.makeFirstResponder(chosen)
            }
            chosen = nil
        }
        let message = busy ?? error
        let prior = status.stringValue
        status.stringValue = message ?? "Messages go to your provider and count toward your plan."
        let failed = busy == nil && error != nil
        warning.isHidden = !failed
        status.isSelectable = failed
        status.textColor = failed ? .labelColor : .secondaryLabelColor
        if let message, message != prior, let window, window.isVisible {
            NSAccessibility.post(
                element: window, notification: .announcementRequested,
                userInfo: [.announcement: message, .priority: NSAccessibilityPriorityLevel.high.rawValue])
        }
        needsLayout = true
    }

    package override func layout() {
        super.layout()
        let center = bounds.midX
        let top = (bounds.height - Self.size.height) / 2
        let width = min(362, bounds.width - 40)
        material.frame = bounds
        artwork.place(0, top, bounds.width, 166)
        heading.place(0, top + 161, bounds.width, 39)
        detail.place(0, top + 201, bounds.width, 22)
        codex.place(center - width / 2, top + 245, width, 64)
        claude.place(center - width / 2, top + 319, width, 64)
        more.place(center - 69, top + 396, 138, 30)
        let inset: CGFloat = more.isEnabled && warning.isHidden ? 0 : 12
        let textWidth = bounds.width - 60 - 2 * inset
        let size = status.cell?.cellSize(forBounds: NSRect(x: 0, y: 0, width: textWidth, height: 60)) ?? .zero
        status.place(center + inset - textWidth / 2, top + 459 - size.height / 2, textWidth, size.height)
        spinner.place(center - size.width / 2 - 12, top + 451, 16, 16)
        warning.frame = spinner.frame
    }
}
