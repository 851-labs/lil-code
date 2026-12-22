import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct WelcomeTests {
    private func fixture() -> (NSWindow, WelcomeView) {
        _ = NSApplication.shared
        let view = WelcomeView()
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: WelcomeView.size),
            styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        window.makeFirstResponder(view.start)
        window.layoutIfNeeded()
        view.layoutSubtreeIfNeeded()
        return (window, view)
    }

    @Test func oneAccessibleActionIsReadyBeforeTheFirstFrame() {
        let (window, view) = fixture()
        defer { window.close() }
        var starts = 0
        view.onGetStarted = { starts += 1 }
        let button = view.start
        #expect(window.firstResponder === button)
        #expect(view.subviews.compactMap { $0 as? NSButton } == [button])
        #expect(button.cell?.accessibilityRole() == .button)
        #expect(button.accessibilityLabel() == "Get Started")
        #expect(button.accessibilityHelp()?.contains("new chat") == true)
        #expect(view.bounds.contains(button.frame))
        #expect(button.hitTest(NSPoint(x: button.frame.midX, y: button.frame.midY)) === button)
        button.performClick(nil)
        button.performClick(nil)
        #expect(starts == 1 && !button.isEnabled)
        #expect(!window.isVisible)
    }

    @Test func theCaretTurnStartsAfterTheEditorIsPrepared() throws {
        let (window, view) = fixture()
        defer { window.close() }
        let art = try #require(view.subviews.compactMap { $0 as? WelcomeArt }.first)
        view.animateIn()
        view.onGetStarted = { #expect(!art.motion.departing) }
        view.start.performClick(nil)
        #expect(art.motion.departing == !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
    }

    @Test(arguments: [UInt16(36), 49, 76])
    func returnSpaceAndEnterStartOnce(_ code: UInt16) throws {
        let (window, view) = fixture()
        defer { window.close() }
        var starts = 0
        let original = view.start.frame
        view.onGetStarted = { starts += 1 }
        for repeating in [true, false] {
            let text = code == 49 ? " " : "\r"
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [],
                    timestamp: 0, windowNumber: window.windowNumber, context: nil, characters: text,
                    charactersIgnoringModifiers: text, isARepeat: repeating, keyCode: code))
            window.sendEvent(event)
            #expect(starts == (repeating ? 0 : 1))
        }
        view.layoutSubtreeIfNeeded()
        #expect(view.start.frame == original)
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
        let (window, view) = fixture()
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
