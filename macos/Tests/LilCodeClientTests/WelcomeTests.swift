import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct WelcomeTests {
    private func fixture(_ available: Set<WelcomeView.Provider>) -> (NSWindow, WelcomeView) {
        _ = NSApplication.shared
        let view = WelcomeView()
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: WelcomeView.size),
            styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        view.render(available: available)
        window.makeFirstResponder(view.initialFirstResponder)
        window.layoutIfNeeded()
        view.layoutSubtreeIfNeeded()
        return (window, view)
    }

    @Test func subscriptionIsAnExplicitSingleActionEvenOnTheFirstFrame() {
        let (window, view) = fixture([.codex, .claude])
        defer { window.close() }
        var choices = [WelcomeView.Provider]()
        view.onChoose = { choices.append($0) }
        view.onSetup = { _ in Issue.record("Unexpected repair") }
        view.onMoreOptions = { Issue.record("Unexpected account options") }
        view.animateIn()
        #expect(choices.isEmpty)
        #expect(view.codex.accessibilityLabel()?.contains("ChatGPT subscription") == true)
        #expect(view.claude.accessibilityLabel()?.contains("Claude subscription") == true)
        for button in [view.codex, view.claude] {
            #expect(button.cell?.accessibilityRole() == .button)
            #expect(button.cell?.accessibilityTitle() == button.accessibilityLabel())
            #expect(button.hitTest(NSPoint(x: button.frame.midX, y: button.frame.midY)) === button)
            button.performClick(nil)
        }
        #expect(choices == [.codex, .claude])
        #expect(!window.isVisible)
    }

    @Test func missingToolsAndMoreOptionsDoNotConnect() {
        let (window, view) = fixture([.claude])
        defer { window.close() }
        var repairs = [WelcomeView.Provider]()
        var options = 0
        view.onChoose = { _ in Issue.record("Unexpected connection") }
        view.onSetup = { repairs.append($0) }
        view.onMoreOptions = { options += 1 }
        #expect(window.firstResponder === view.claude)
        #expect(view.codex.title.contains("Set up Codex"))
        view.codex.performClick(nil)
        view.render(available: [])
        view.claude.performClick(nil)
        #expect(repairs == [.codex, .claude])
        #expect(options == 0)
        view.more.performClick(nil)
        #expect(options == 1)
    }

    @Test func keyboardSelectionAndRetryKeepTheSameAccountAndLayout() throws {
        let (window, view) = fixture([.codex, .claude])
        defer { window.close() }
        let buttons = [view.codex, view.claude, view.more]
        let original = buttons.map(\.frame)
        var choices = [WelcomeView.Provider]()
        view.onChoose = { [weak view] in
            choices.append($0)
            view?.render(available: [.codex, .claude], busy: "Connecting…")
        }
        func key(_ text: String, _ code: UInt16, repeating: Bool = false) throws {
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: window.windowNumber, context: nil, characters: text,
                    charactersIgnoringModifiers: text, isARepeat: repeating, keyCode: code))
            window.sendEvent(event)
        }
        try key("\t", 48)
        #expect(window.firstResponder === view.claude)
        try key("\u{f701}", 125)
        #expect(window.firstResponder === view.more)
        try key("\u{f700}", 126)
        #expect(window.firstResponder === view.claude)
        try key("\r", 36)
        #expect(choices == [.claude])
        view.layoutSubtreeIfNeeded()
        #expect(buttons.map(\.frame) == original)
        #expect(buttons.allSatisfy { !$0.isEnabled })
        view.codex.performClick(nil)
        #expect(choices == [.claude])
        let error = "Sign in to Claude Code using claude auth login in Terminal, then try again."
        view.render(available: [.codex, .claude], error: error)
        view.layoutSubtreeIfNeeded()
        #expect(view.status.stringValue == error)
        #expect(view.status.isSelectable)
        #expect(view.bounds.contains(view.status.frame))
        #expect(!view.more.frame.intersects(view.status.frame))
        #expect(buttons.map(\.frame) == original)
        #expect(window.firstResponder === view.claude)
        try key("\r", 36, repeating: true)
        #expect(choices == [.claude])
        try key(" ", 49)
        #expect(choices == [.claude, .claude])
    }

    @Test func reducedMotionKeepsTheRestingMark() {
        _ = NSApplication.shared
        let art = WelcomeArt()
        art.animateIn(reduceMotion: true)
        art.connect(true, reduceMotion: true)
        #expect(art.progress == 1)
        #expect(art.caret == 0)
        art.animateIn(reduceMotion: false)
        #expect(art.progress == 1)
    }
}
