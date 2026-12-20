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

    @Test func theCaretTurnStartsAfterTheEditorIsPrepared() throws {
        let (window, view) = fixture([.codex])
        defer { window.close() }
        let art = try #require(view.subviews.compactMap { $0 as? WelcomeArt }.first)
        view.animateIn()
        view.onChoose = { [weak view] _ in
            view?.render(available: [.codex], busy: "Connecting…")
            #expect(!art.motion.departing)
        }
        view.codex.performClick(nil)
        #expect(art.motion.departing == !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
        view.render(available: [.codex], error: "Try again.")
        #expect(!art.motion.departing)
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
        let now = CACurrentMediaTime()
        #expect(!art.motion.moving(at: now))
        #expect(art.motion.frame(at: now, dark: false).caret == 0)
        art.animateIn(reduceMotion: false)
        #expect(!art.motion.moving(at: now))
    }

    @Test func ratesFollowTheDisplayAndEnergyMode() {
        #expect(WelcomeArt.frameRate(maximum: 120, lowPower: false).preferred == 120)
        #expect(WelcomeArt.frameRate(maximum: 60, lowPower: false).maximum == 60)
        #expect(WelcomeArt.frameRate(maximum: 120, lowPower: true).maximum == 60)
        #expect(WelcomeArt.frameRate(maximum: 48, lowPower: true).minimum == 30)
    }

    @Test func displayTimestampsSettleAndAnEarlyClickStopsTheReveal() {
        var motion = HeroMotion()
        motion.begin(at: 10)
        for fps in [60.0, 120.0] {
            let frame = motion.frame(at: 10 + 1 / fps, dark: true)
            #expect(abs(frame.seconds - Float(1 / fps)) < 0.0001)
            #expect(frame.dark)
        }
        #expect(motion.moving(at: 14.19))
        #expect(!motion.moving(at: 14.21))
        #expect(motion.frame(at: 120, dark: false).seconds == HeroFrame.duration)
        motion.connect(true, at: 10.1)
        #expect(motion.departing)
        #expect(motion.moving(at: 10.18))
        #expect(abs(motion.frame(at: 10.19, dark: false).caret - 0.5) < 0.001)
        #expect(!motion.moving(at: 10.3))
        #expect(motion.frame(at: 10.3, dark: false).caret == 1)
        motion.connect(false, at: 10.3)
        #expect(!motion.departing)
        #expect(motion.moving(at: 10.4))
        #expect(motion.frame(at: 10.5, dark: false).caret == 0)
        motion.connect(true, at: 15)
        let mid = motion.frame(at: 15.08, dark: true)
        motion.connect(false, at: 15.08)
        #expect(motion.frame(at: 15.08, dark: true) == mid)
        #expect(!motion.moving(at: 15.3))
    }

    @Test func metalPostersMatchThePanelAndTheCaretIsDistinct() async throws {
        _ = NSApplication.shared
        do {
            try await WelcomeView.prepareArtwork()
        } catch HeroRenderer.Failure.unavailable {
            // A headless Mac can use the native opening image without Metal.
            return
        }
        #expect(WelcomeView.hasPreparedArtwork)
        let artwork = try #require(WelcomeView.prepared)
        let (window, view) = fixture([.codex])
        defer { window.close() }
        let art = try #require(view.subviews.compactMap { $0 as? WelcomeArt }.first)
        #expect(art.frame == NSRect(x: 0, y: 0, width: 500, height: 166))
        for dark in [false, true] {
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            let poster = dark ? artwork.dark : artwork.light
            #expect(poster.width == 1000 && poster.height == 332)
            let bytes = try #require(poster.dataProvider?.data)
            let pixels = try #require(CFDataGetBytePtr(bytes))
            let bottom = poster.bytesPerRow * (poster.height - 1)
            let expected = dark ? 30 : 255
            for channel in 0..<3 {
                #expect(abs(Int(pixels[bottom + channel]) - expected) <= 1)
            }
            let caret = try await WelcomeView.sampleHero(seconds: 4.2, caret: 1, dark: dark)
            let cursor = try #require(caret.dataProvider?.data)
            #expect(!CFEqual(bytes, cursor))
            let bitmap = try #require(art.bitmapImageRepForCachingDisplay(in: art.bounds))
            art.cacheDisplay(in: art.bounds, to: bitmap)
            #expect(bitmap.pixelsHigh > 0)
            #expect(!window.isVisible)
        }
    }
}
