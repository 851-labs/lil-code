import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct ControlTests {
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
