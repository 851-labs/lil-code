import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct ControlTests {
    @Test func glassControlsHaveNativeActionsAndLabels() {
        _ = NSApplication.shared
        let button = GlassButton("sidebar.left", "Toggle sidebar")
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
