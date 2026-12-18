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
