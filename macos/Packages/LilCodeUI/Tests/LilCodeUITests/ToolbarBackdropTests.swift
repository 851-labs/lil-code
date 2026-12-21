import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct ToolbarBackdropTests {
    @Test func hoverRuleAdaptsToLiveAppearanceChanges() {
        _ = NSApplication.shared
        let bar = ToolbarBackdrop()
        bar.appearance = NSAppearance(named: .aqua)
        let light = bar.separator.fill
        bar.appearance = NSAppearance(named: .darkAqua)
        #expect(light == .separatorColor)
        #expect(bar.separator.fill == .white.withAlphaComponent(0.07))
        bar.appearance = NSAppearance(named: .aqua)
        #expect(bar.separator.fill == light)
    }

    @Test func scrollingKeepsTheHoverTintAndHairlineUntilBothHaveEnded() throws {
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
        let region = try #require(material.superview)
        func pointer(_ inside: Bool) throws {
            let event = try #require(
                NSEvent.enterExitEvent(
                    with: inside ? .mouseEntered : .mouseExited, location: .zero, modifierFlags: [],
                    timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                    trackingNumber: 0, userData: nil))
            if inside { bar.mouseEntered(with: event) } else { bar.mouseExited(with: event) }
        }
        #expect(material.isHidden && tint.alphaValue == 0 && region.backgroundFilters.isEmpty)
        #expect(
            bar.trackingAreas.contains {
                $0.options.contains([.inVisibleRect, .mouseEnteredAndExited, .activeInKeyWindow])
            })
        try pointer(true)
        #expect(material.isHidden && tint.alphaValue == 1)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 1))
        #expect(!material.isHidden && tint.alphaValue == 1)
        #expect(region.superview === scroll && region.convert(region.bounds, to: bar) == bar.bounds)
        #expect(!bar.clipsToBounds && !tint.clipsToBounds && region.clipsToBounds)
        #expect(bar.separator.convert(bar.separator.bounds, to: bar).minY == bar.bounds.maxY)
        if NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency {
            #expect(region.backgroundFilters.isEmpty && material.alphaValue == 1)
        } else {
            #expect(!region.backgroundFilters.isEmpty && material.alphaValue < 1)
        }
        try pointer(false)
        #expect(!material.isHidden && tint.alphaValue == 1)
        #expect(root.hitTest(root.convert(CGPoint(x: 100, y: 28), to: root.superview)) === bar)
        #expect(
            root.hitTest(root.convert(CGPoint(x: 100, y: 53), to: root.superview))?.isDescendant(of: scroll)
                == true)
        try pointer(true)
        scroll.contentView.scroll(to: .zero)
        #expect(material.isHidden && tint.alphaValue == 1 && region.backgroundFilters.isEmpty)
        try pointer(false)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: -3))
        #expect(material.isHidden && tint.alphaValue == 0)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 130))
        #expect(!material.isHidden && tint.alphaValue == 1)
        scroll.contentView.scroll(to: .zero)
        #expect(material.isHidden && tint.alphaValue == 0)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 130))
        bar.track(nil)
        #expect(material.isHidden && region.backgroundFilters.isEmpty)
        #expect(region.superview == nil)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 190))
        #expect(material.isHidden)
        bar.track(scroll)
        #expect(!material.isHidden && tint.alphaValue == 1)

        bar.useSystemScrollEdge()
        try pointer(true)
        #expect(region.superview == nil)
        #expect(material.isHidden && region.backgroundFilters.isEmpty && tint.alphaValue == 0)
        bar.track(nil)
        #expect(material.isHidden && tint.alphaValue == 1)
        bar.track(scroll)
        #expect(material.isHidden && tint.alphaValue == 0)
    }
}
