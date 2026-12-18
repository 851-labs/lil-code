import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct GlassPickerTests {
    @Test func theNativeControlHandlesPressesAndTheSelectionFollowsIt() throws {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 500, height: 100),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let picker = GlassPicker(["Day", "Week", "Month"], selected: 1, name: "Date range")
        window.contentView?.addSubview(picker)
        picker.setFrameSize(picker.intrinsicContentSize)
        window.layoutIfNeeded()

        let container: NSView
        if #available(macOS 26, *) {
            let glass = try #require(picker.subviews.first as? NSGlassEffectView)
            container = try #require(glass.contentView)
        } else {
            container = picker
        }
        let control = try #require(container.subviews.compactMap { $0 as? NSSegmentedControl }.first)
        #expect(control.accessibilityLabel() == "Date range")
        #expect(!control.refusesFirstResponder)
        #expect(control.trackingMode == .selectOne && picker.selectedIndex == 1)
        let buttons = try #require(control.cell?.accessibilityChildren() as? [NSAccessibilityProtocol])
        try #require(buttons.count == 3)
        var changes = [Int]()
        picker.onChange = { changes.append($0) }
        for index in [2, 0, 1] {
            picker.setFrameSize(
                CGSize(
                    width: picker.intrinsicContentSize.width + CGFloat(index * 24),
                    height: picker.intrinsicContentSize.height))
            window.layoutIfNeeded()
            let center = CGFloat(index * 2 + 1) * picker.bounds.width / 6
            let point = picker.convert(CGPoint(x: center, y: picker.bounds.midY), to: picker.superview)
            let hit = try #require(picker.hitTest(point))
            #expect(hit === control || hit.isDescendant(of: control))
            _ = buttons[index].accessibilityPerformPress()
            window.layoutIfNeeded()
            #expect(picker.selectedIndex == index)
            if #available(macOS 26, *) {
                let highlight = try #require(container.subviews.compactMap { $0 as? Surface }.first)
                #expect(abs(highlight.frame.midX - center) <= 1)
                #expect(control.frame == picker.bounds)
                #expect(!highlight.isAccessibilityElement())
            }
        }
        #expect(changes == [2, 0, 1])
    }
}
