import AppKit
import LilCodeUI

/// Getting started opens the editor. Neither availability nor billing
/// decisions are part of first launch.
package final class WelcomeView: Surface {
    package static let size = NSSize(width: 500, height: 324)
    package var onGetStarted: () -> Void = {}
    private let material = NSVisualEffectView()
    private let artwork = WelcomeArt()
    private let heading = label("Welcome to Lil Code", 30, .labelColor, .bold)
    private let detail = label("Start a conversation. Add a project anytime.", 15, .secondaryLabelColor)
    package let start: ActionButton = WelcomeButton("", "Get Started", role: .primary, size: .large)

    package init() {
        super.init()
        frame.size = Self.size
        material.material = .windowBackground
        material.blendingMode = .behindWindow
        material.state = .active
        heading.alignment = .center
        detail.alignment = .center
        start.font = .systemFont(ofSize: 15, weight: .semibold)
        start.focusRingType = .exterior
        start.setAccessibilityHelp("Open a new chat. Choose a harness whenever you’re ready.")
        start.invoke = { [weak self] in
            guard let self, start.isEnabled else { return }
            start.isEnabled = false
            onGetStarted()
            // Begin the caret response only after the editor can take input.
            artwork.connect(true)
        }
        add(material, artwork, heading, detail, start)
    }

    package required init?(coder: NSCoder) { nil }

    package func showReconnectNotice() {
        detail.usesSingleLineMode = false
        detail.lineBreakMode = .byWordWrapping
        detail.maximumNumberOfLines = 2
        detail.stringValue =
            "Reconnect your accounts to use this new profile.\nYour chats and drafts are still available in Lil Code 0.1.0."
        needsLayout = true
    }

    package func animateIn() {
        layoutSubtreeIfNeeded()
        artwork.animateIn()
    }

    package override func layout() {
        super.layout()
        let top = (bounds.height - Self.size.height) / 2
        material.frame = bounds
        artwork.place(0, top, bounds.width, 166)
        let extra: CGFloat = detail.maximumNumberOfLines == 2 ? 18 : 0
        heading.place(0, top + 161 - extra / 2, bounds.width, 39)
        detail.place(0, top + 201 - extra / 2, bounds.width, 22 + extra)
        let width = min(224, bounds.width - 40)
        start.place(bounds.midX - width / 2, top + 240 + extra / 2, width, 48)
    }
}

private final class WelcomeButton: ActionButton {
    override var acceptsFirstResponder: Bool { isEnabled }

    override func keyDown(with event: NSEvent) {
        guard event.modifierFlags.intersection([.command, .option, .control]).isEmpty,
            [36, 49, 76].contains(event.keyCode)
        else {
            super.keyDown(with: event)
            return
        }
        if !event.isARepeat { performClick(nil) }
    }
}
