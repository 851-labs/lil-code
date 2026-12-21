import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct ToolbarBackdropTests {
    @Test func hoverRuleAdaptsToLiveAppearanceChanges() {
        _ = NSApplication.shared
        let bar = ToolbarBackdrop()
        bar.appearance = NSAppearance(named: .aqua)
        let light = bar.separator.alphaValue
        bar.appearance = NSAppearance(named: .darkAqua)
        let dark = bar.separator.alphaValue
        #expect(light == 1 && dark > 0 && dark < light)
        bar.appearance = NSAppearance(named: .aqua)
        #expect(bar.separator.alphaValue == light)
    }

    @Test func hoverAndScrollingHaveIndependentLifetimes() throws {
        _ = NSApplication.shared
        let root = Surface()
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 420, height: 320),
            styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = root
        let page = Surface()
        page.place(0, 0, 420, 1000)
        let scroll = scrollView(page)
        let bar = ToolbarBackdrop()
        root.add(scroll, bar)
        scroll.frame = root.bounds
        bar.place(0, 0, 420, 52)
        bar.track(scroll)
        window.layoutIfNeeded()
        let tint = try #require(bar.separator.superview)
        let material = bar.frost
        func pointer(_ inside: Bool) throws {
            let event = try #require(
                NSEvent.enterExitEvent(
                    with: inside ? .mouseEntered : .mouseExited, location: .zero, modifierFlags: [],
                    timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                    trackingNumber: 0, userData: nil))
            if inside { bar.mouseEntered(with: event) } else { bar.mouseExited(with: event) }
        }
        #expect(material.isHidden && tint.alphaValue == 0 && bar.backgroundFilters.isEmpty)
        #expect(
            bar.trackingAreas.contains {
                $0.options.contains([.inVisibleRect, .mouseEnteredAndExited, .activeInKeyWindow])
            })
        try pointer(true)
        #expect(material.isHidden && tint.alphaValue == 1)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 1))
        #expect(!material.isHidden && tint.alphaValue == 0 && bar.clipsToBounds)
        if NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency {
            #expect(bar.backgroundFilters.isEmpty && material.alphaValue == 1)
        } else {
            #expect(!bar.backgroundFilters.isEmpty && material.alphaValue < 1)
        }
        try pointer(false)
        #expect(!material.isHidden && tint.alphaValue == 0)
        #expect(root.hitTest(root.convert(CGPoint(x: 100, y: 28), to: root.superview)) === bar)
        #expect(
            root.hitTest(root.convert(CGPoint(x: 100, y: 53), to: root.superview))?.isDescendant(of: scroll)
                == true)
        try pointer(true)
        scroll.contentView.scroll(to: .zero)
        #expect(material.isHidden && tint.alphaValue == 1 && bar.backgroundFilters.isEmpty)
        try pointer(false)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: -3))
        #expect(material.isHidden && tint.alphaValue == 0)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 130))
        bar.track(nil)
        #expect(material.isHidden && bar.backgroundFilters.isEmpty)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 190))
        #expect(material.isHidden)
        bar.track(scroll)
        #expect(!material.isHidden)
    }
}
