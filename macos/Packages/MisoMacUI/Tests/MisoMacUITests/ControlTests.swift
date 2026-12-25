import AppKit
import Testing

@testable import MisoMacUI

@MainActor
struct ControlTests {
    @Test func ghostButtonsUseNativeRolloverWithoutMovingOrChangingActions() throws {
        _ = NSApplication.shared
        let circle = ActionButton.circular("plus", tip: "Add note", style: .ghost)
        let title = ActionButton("", "Clear", style: .ghost)
        let combo = ComboBox("Harness", placeholder: "Search")
        for button in [circle, title, combo] {
            #expect(button.showsBorderOnlyWhileMouseInside && button.bezelStyle == .accessoryBar)
            let cell = try #require(button.cell as? NSButtonCell)
            button.sizeToFit()
            let frame = button.frame
            for type in [NSEvent.EventType.mouseEntered, .mouseExited] {
                let event = try #require(
                    NSEvent.enterExitEvent(
                        with: type, location: .zero, modifierFlags: [], timestamp: 0,
                        windowNumber: 0, context: nil, eventNumber: 1, trackingNumber: 0, userData: nil))
                if type == .mouseEntered { cell.mouseEntered(with: event) } else { cell.mouseExited(with: event) }
                #expect(button.frame == frame && button.fittingSize.width <= frame.width + 1)
            }
        }
        #expect(circle.accessibilityLabel() == "Add note" && combo.accessibilityRole() == .popUpButton)
        #expect(!ActionButton("", "Clear").showsBorderOnlyWhileMouseInside)
        var calls = 0
        circle.invoke = { calls += 1 }
        circle.performClick(nil)
        circle.isEnabled = false
        circle.performClick(nil)
        #expect(calls == 1)
    }

    private func wheel(_ y: Int32) throws -> NSEvent {
        let delta = try #require(
            CGEvent(
                scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: y, wheel2: 0, wheel3: 0))
        return try #require(NSEvent(cgEvent: delta))
    }

    @Test func embeddedDocumentsHandOffAtEitherEdgeWithoutChangingOrdinaryLists() throws {
        final class Page: NSScrollView {
            var ticks = 0
            override func scrollWheel(with event: NSEvent) { ticks += 1 }
        }

        _ = NSApplication.shared
        let page = Page(frame: .init(x: 0, y: 0, width: 360, height: 440))
        let content = Surface()
        content.place(0, 0, 360, 1000)
        page.documentView = content
        let text = Surface()
        text.place(0, 0, 360, 500)
        let transcript = scrollView(text, forwardsAtEdges: true)
        content.addSubview(transcript)
        transcript.place(0, 0, 360, 250)
        page.layoutSubtreeIfNeeded()
        transcript.scrollWheel(with: try wheel(45))
        #expect(page.ticks == 1)
        transcript.contentView.scroll(to: .init(x: 0, y: 250))
        transcript.scrollWheel(with: try wheel(-45))
        #expect(page.ticks == 2)
        transcript.scrollWheel(with: try wheel(45))
        #expect(page.ticks == 2)
        let list = scrollView(Surface())
        content.addSubview(list)
        list.place(0, 250, 360, 250)
        list.documentView?.place(0, 0, 360, 500)
        list.scrollWheel(with: try wheel(45))
        #expect(page.ticks == 2)
    }

    @Test func separatorsUseOneNativePixelWithoutTintingTheJointTwice() {
        _ = NSApplication.shared
        let thin = NSSplitView()
        thin.dividerStyle = .thin
        let vertical = WindowSeparator(.vertical)
        let horizontal = WindowSeparator(.horizontal)
        horizontal.place(0, 52, 512, 1)
        vertical.place(511, 0, 1, 640)
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            NSAppearance(named: appearance)?.performAsCurrentDrawingAppearance {
                #expect(vertical.fill.usingColorSpace(.sRGB) == thin.dividerColor.usingColorSpace(.sRGB))
                #expect(horizontal.fill == .separatorColor)
            }
        }
        for scale: CGFloat in [1, 2] {
            horizontal.endsAtSplitter = true
            let end = horizontal.stroke(at: scale)
            let split = vertical.stroke(at: scale).offsetBy(dx: vertical.frame.minX, dy: 0)
            #expect(split.width * scale == 1 && end.height * scale == 1)
            #expect(end.maxX == split.minX && split.maxX == 512)
            horizontal.endsAtSplitter = false
            #expect(horizontal.stroke(at: scale).maxX == 512)
        }
    }

    @Test func glassControlsHaveNativeActionsAndLabels() {
        _ = NSApplication.shared
        let button = ToolbarPanelButton("sidebar.left", "Toggle sidebar")
        var presses = 0
        button.invoke = { presses += 1 }
        button.performClick(nil)
        #expect(presses == 1)
        #expect(button.accessibilityLabel() == "Toggle sidebar")
        #expect(button.frame.size == CGSize(width: 36, height: 36))
        let configuration = NSImage.SymbolConfiguration(
            pointSize: NSFont.systemFontSize, weight: .medium, scale: .large)
        #expect(button.symbolConfiguration == configuration)
        if #available(macOS 26, *) {
            #expect(button.bezelStyle == .glass && button.borderShape == .circle)
        }
    }

    @Test func systemSplitItemsFillTheRequestedWidth() {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: .init(x: 0, y: 0, width: 820, height: 500),
            styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        for role in [MaterialPane.Role.sidebar, .inspector] {
            let pane = MaterialPane(role)
            window.contentView?.addSubview(pane)
            for width: CGFloat in [188, 254, 480, 290] {
                pane.place(0, 0, width, 500)
                window.layoutIfNeeded()
                #expect(pane.content.bounds.size == pane.bounds.size)
                #expect(pane.content.isDescendant(of: pane))
            }
            pane.removeFromSuperview()
        }
    }

    @Test(arguments: [60, 120]) func panelRespondsInTheClickTransaction(_ rate: Int) {
        let motion = PanelMotion()
        var frames = [CGPoint]()
        motion.changed = { [weak motion] in
            if let motion { frames.append(motion.value) }
        }
        let open = CGPoint(x: 254, y: 310)
        motion.beginSlide(to: open, at: 10, framesPerSecond: rate)
        let first = motion.value
        #expect(frames == [first])
        #expect(first.x > 0 && first.x < open.x)
        #expect(first.y > 0 && first.y < open.y)
        // An early callback must never move the panel backwards.
        motion.advance(to: 10.001, reduceMotion: false)
        #expect(frames == [first])
        motion.advance(to: 10.04, reduceMotion: false)
        let second = motion.value
        #expect(second.x > first.x)
        motion.beginSlide(to: .zero, at: 10.04, framesPerSecond: rate)
        #expect(motion.value.x > 0 && motion.value.x < second.x)
        motion.advance(to: 10.05, reduceMotion: true)
        #expect(frames.last == CGPoint.zero)
    }

    @Test func reversingPanelsStartsFromTheLastDisplayedFrame() {
        let motion = PanelMotion()
        let open = CGPoint(x: 254, y: 310)
        motion.beginSlide(to: open, at: 0)
        motion.advance(to: 0.07, reduceMotion: false)
        let middle = motion.value
        #expect(middle.x > 0 && middle.x < open.x)
        motion.beginSlide(to: .zero, at: 0.07)
        motion.advance(to: 0.07, reduceMotion: false)
        #expect(motion.value == middle)
        motion.advance(to: 0.08, reduceMotion: true)
        #expect(motion.value == .zero)
    }
}
