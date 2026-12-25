import AppKit
import Testing

@testable import MisoMacUI

@MainActor
struct ToolbarBackdropTests {
    private final class VisibleWindow: NSWindow {
        override var isVisible: Bool { true }
    }

    private func mount(in window: NSWindow) -> (Surface, NSScrollView, ToolbarBackdrop) {
        let root = Surface()
        window.contentView = root
        let page = Surface()
        page.place(0, 0, 420, 1000)
        let scroll = scrollView(page)
        scroll.wantsLayer = true
        scroll.layer?.contentsScale = window.backingScaleFactor
        let bar = ToolbarBackdrop()
        root.add(scroll, bar)
        scroll.frame = root.bounds
        bar.place(0, 0, 420, 52)
        bar.track(scroll)
        window.layoutIfNeeded()
        return (root, scroll, bar)
    }

    private func pointer(_ inside: Bool, over bar: ToolbarBackdrop) throws {
        let event = try #require(
            NSEvent.enterExitEvent(
                with: inside ? .mouseEntered : .mouseExited, location: .zero, modifierFlags: [],
                timestamp: 0, windowNumber: bar.window?.windowNumber ?? 0, context: nil, eventNumber: 0,
                trackingNumber: 0, userData: nil))
        if inside { bar.mouseEntered(with: event) } else { bar.mouseExited(with: event) }
    }

    private func visibleWindow() -> NSWindow {
        let window = VisibleWindow(
            contentRect: CGRect(x: 0, y: 0, width: 420, height: 320),
            styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        return window
    }

    @Test func onlyScrollingUsesTheFasterFade() throws {
        _ = NSApplication.shared
        guard !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        let window = visibleWindow()
        defer { window.close() }
        let (_, scroll, bar) = mount(in: window)
        let tint = try #require(bar.separator.superview?.layer)
        func move(_ y: CGFloat) {
            scroll.contentView.scroll(to: CGPoint(x: 0, y: y))
        }
        func fade(_ layer: CALayer, to target: Float, duration: Double) throws {
            let animation = try #require(layer.animation(forKey: "frost") as? CABasicAnimation)
            #expect(animation.keyPath == "opacity")
            #expect(animation.toValue as? Float == target)
            #expect(animation.duration == duration)
            #expect(animation.timingFunction == CAMediaTimingFunction(name: .easeInEaseOut))
            layer.removeAnimation(forKey: "frost")
        }

        try pointer(true, over: bar)
        try fade(tint, to: 1, duration: 0.22)
        try pointer(false, over: bar)
        try fade(tint, to: 0, duration: 0.35)
        move(1)
        try fade(tint, to: 1, duration: 0.15)
        move(80)
        try pointer(true, over: bar)
        move(0)
        #expect(tint.animation(forKey: "frost") == nil)
        try pointer(false, over: bar)
        try fade(tint, to: 0, duration: 0.35)
        move(1)
        try fade(tint, to: 1, duration: 0.15)
        move(0)
        try fade(tint, to: 0, duration: 0.2)

        bar.useSystemScrollEdge()
        try pointer(true, over: bar)
        #expect(scroll.layer?.mask == nil && tint.opacity == 0 && tint.animationKeys() == nil)
        try pointer(false, over: bar)
        #expect(scroll.layer?.mask == nil && tint.opacity == 0 && tint.animationKeys() == nil)
        move(1)
        let mask = try #require(scroll.layer?.mask)
        let strip = try #require(mask.sublayers?.first)
        let body = try #require(mask.sublayers?.last)
        #expect(strip.frame.maxY == 52 + 1 / window.backingScaleFactor)
        #expect(body.frame.minY == strip.frame.maxY && body.frame.maxY == scroll.bounds.height)
        scroll.setFrameSize(CGSize(width: 460, height: 360))
        scroll.layer?.layoutIfNeeded()
        #expect(mask.bounds.size == scroll.bounds.size)
        #expect(strip.frame.maxY == 52 + 1 / window.backingScaleFactor)
        #expect(body.frame.minY == strip.frame.maxY && body.frame.maxY == scroll.bounds.height)
        #expect(strip.animation(forKey: "frost")?.fillMode == .backwards)
        try fade(strip, to: 1, duration: 0.15)
        move(50)
        #expect(scroll.layer?.mask === mask)
        #expect(strip.animation(forKey: "frost") == nil && body.animationKeys() == nil)
        move(0)
        #expect(scroll.layer?.mask == nil)
        #expect(tint.animation(forKey: "frost")?.fillMode == .backwards)
        try fade(tint, to: 0, duration: 0.2)
        try pointer(true, over: bar)
        move(10)
        try pointer(false, over: bar)
        #expect(scroll.layer?.mask == nil && tint.animation(forKey: "frost") == nil)
        move(0)
        try fade(tint, to: 0, duration: 0.2)
        move(60)
        bar.track(nil)
        #expect(scroll.layer?.mask == nil && tint.animation(forKey: "frost") == nil)

        let existing = CALayer()
        scroll.layer?.mask = existing
        bar.track(scroll)
        move(0)
        move(10)
        bar.track(nil)
        #expect(scroll.layer?.mask === existing)
    }

    @Test func liveScrollReturnsToTheTopWithOnlyOneFrostedEdge() throws {
        _ = NSApplication.shared
        guard !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        let window = visibleWindow()
        defer { window.close() }
        let (_, scroll, bar) = mount(in: window)
        let tint = try #require(bar.separator.superview?.layer)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 80))
        bar.useSystemScrollEdge()
        let wheel = try #require(
            CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: 80, wheel2: 0, wheel3: 0))
        wheel.setIntegerValueField(.scrollWheelEventScrollPhase, value: Int64(NSEvent.Phase.began.rawValue))
        scroll.scrollWheel(with: try #require(NSEvent(cgEvent: wheel)))
        // Let AppKit start the gesture, then drive the clip view through
        // the top and its elastic rebound without waiting for display ticks.
        scroll.contentView.scroll(to: .zero)
        #expect(tint.opacity == 0 && tint.animationKeys() == nil)
        let mask = try #require(scroll.layer?.mask)
        let strip = try #require(mask.sublayers?.first)
        let exit = try #require(strip.animation(forKey: "frost") as? CAAnimationGroup)
        let fade = try #require(exit.animations?.first as? CABasicAnimation)
        #expect(fade.duration == 0.2 && (fade.toValue as? Float) == 0)
        #expect(exit.duration > fade.duration && strip.opacity == 0)
        #expect(mask.sublayers?.last?.opacity == 1)

        scroll.contentView.scroll(to: CGPoint(x: 0, y: -2))
        scroll.contentView.scroll(to: .zero)
        let center = NotificationCenter.default
        center.post(name: NSScrollView.didEndLiveScrollNotification, object: scroll)
        #expect(scroll.layer?.mask === mask && tint.animationKeys() == nil)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 8))
        #expect(scroll.layer?.mask !== mask)
        scroll.contentView.scroll(to: .zero)
        #expect(scroll.layer?.mask == nil && tint.animation(forKey: "frost") != nil)

        center.post(name: NSScrollView.willStartLiveScrollNotification, object: scroll)
        bar.track(nil)
        bar.track(scroll)
        scroll.contentView.scroll(to: CGPoint(x: 0, y: 5))
        scroll.contentView.scroll(to: .zero)
        #expect(scroll.layer?.mask == nil && tint.animation(forKey: "frost") != nil)
    }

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
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 420, height: 320),
            styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let (root, scroll, bar) = mount(in: window)
        let tint = try #require(bar.separator.superview)
        let material = bar.frost
        let region = try #require(material.superview)
        #expect(material.isHidden && tint.alphaValue == 0 && region.backgroundFilters.isEmpty)
        #expect(
            bar.trackingAreas.contains {
                $0.options.contains([.inVisibleRect, .mouseEnteredAndExited, .activeInKeyWindow])
            })
        try pointer(true, over: bar)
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
        try pointer(false, over: bar)
        #expect(!material.isHidden && tint.alphaValue == 1)
        #expect(root.hitTest(root.convert(CGPoint(x: 100, y: 28), to: root.superview)) === bar)
        #expect(
            root.hitTest(root.convert(CGPoint(x: 100, y: 53), to: root.superview))?.isDescendant(of: scroll)
                == true)
        try pointer(true, over: bar)
        scroll.contentView.scroll(to: .zero)
        #expect(material.isHidden && tint.alphaValue == 1 && region.backgroundFilters.isEmpty)
        try pointer(false, over: bar)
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
        try pointer(true, over: bar)
        #expect(region.superview == nil)
        #expect(material.isHidden && region.backgroundFilters.isEmpty && tint.alphaValue == 0)
        bar.track(nil)
        #expect(material.isHidden && tint.alphaValue == 1)
        bar.track(scroll)
        #expect(material.isHidden && tint.alphaValue == 0)
    }
}
