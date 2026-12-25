import AppKit
import Testing

@testable import MisoMacUI

@MainActor struct OverlayHoverTests {
    private func window(_ content: NSView) -> NSWindow {
        _ = NSApplication.shared
        let host = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 600, height: 420),
            styleMask: .titled, backing: .buffered, defer: false)
        host.isReleasedWhenClosed = false
        host.contentView = content
        host.layoutIfNeeded()
        return host
    }

    @Test func popperFollowsItsAnchorAndRestoresCurrentHelpEvenOnRemoval() throws {
        let root = Surface()
        let host = window(root)
        defer { host.close() }
        let trigger = NSButton()
        let under = ActionButton("", "Show code")
        let beside = ActionButton("", "Copy")
        let nested = Surface()
        nested.add(under, beside)
        root.add(trigger, nested)
        trigger.place(120, 40, 80, 28)
        nested.place(60, 80, 430, 100)
        under.place(80, 5, 100, 28)
        beside.place(300, 5, 90, 28)
        let content = ActionButton("", "Choose")
        let popper = Popper(content: content) { _ in CGSize(width: 164, height: 80) }
        let point = under.convert(CGPoint(x: 30, y: 14), to: nil)
        #expect(under.receivesHover(at: point))
        try #require(popper.present(relativeTo: trigger))
        #expect(under.toolTip == nil)
        #expect(beside.toolTip == "Copy")
        #expect(content.toolTip == "Choose")
        #expect(!under.receivesHover(at: point))
        #expect(content.receivesHover(at: point))
        under.toolTip = "Show new code"
        NotificationCenter.default.post(name: NSWindow.didUpdateNotification, object: host)
        #expect(under.toolTip == nil)
        trigger.place(330, 40, 80, 28)
        popper.reposition()
        #expect(under.toolTip == "Show new code")
        #expect(beside.toolTip == nil)
        popper.removeFromSuperview()
        #expect(beside.toolTip == "Copy")
        #expect(under.receivesHover(at: point))
    }

    @Test func closingOneLayerLeavesHelpSuppressedUntilTheLastCoverIsGone() throws {
        let root = Surface()
        let host = window(root)
        defer { host.close() }
        let behind = ActionButton("", "Copy")
        let palette = CommandPalette()
        let trigger = NSButton()
        root.add(behind, trigger, palette)
        trigger.place(150, 45, 80, 28)
        behind.place(170, 80, 80, 28)
        palette.frame = root.bounds
        palette.present([PaletteAction("New", icon: "plus", run: {})])
        let popper = Popper(content: Surface()) { _ in CGSize(width: 150, height: 90) }
        try #require(popper.present(relativeTo: trigger))
        #expect(behind.toolTip == nil)
        palette.dismiss()
        #expect(behind.toolTip == nil)
        popper.dismiss(animated: true)
        #expect(behind.toolTip == "Copy")
        popper.removeFromSuperview()
    }

    @Test func paletteClearsHoverAndKeepsOtherWindowsAndSiblingHelpIndependent() throws {
        let root = Surface()
        let host = window(root)
        let second = Surface()
        let other = window(second)
        defer {
            host.close()
            other.close()
        }
        let otherButton = ActionButton("", "Other")
        let button = ActionButton("", "Open")
        let group = ToolbarHistoryButtons("History", back: "Back", forward: "Forward")
        group.update(back: true, forward: true)
        let glass = group.glassView()
        let palette = CommandPalette()
        second.addSubview(otherButton)
        root.add(button, glass, palette)
        button.place(280, 175, 90, 30)
        otherButton.frame = button.frame
        glass.place(260, 118, 73, 36)
        palette.frame = root.bounds
        host.layoutIfNeeded()
        let point = group.convert(.init(x: 14, y: 18), to: nil)
        let move = try #require(
            NSEvent.mouseEvent(
                with: .mouseMoved, location: point, modifierFlags: [], timestamp: 1,
                windowNumber: host.windowNumber, context: nil, eventNumber: 1, clickCount: 0, pressure: 0))
        group.mouseMoved(with: move)
        if #available(macOS 26, *) { #expect(group.feedback.alphaValue > 0) }
        palette.present([PaletteAction("New", icon: "plus", run: {})])
        #expect(otherButton.toolTip == "Other" && button.toolTip == nil)
        #expect(group.toolTip(forSegment: 0) == nil && group.toolTip(forSegment: 1) == nil)
        group.mouseMoved(with: move)
        if #available(macOS 26, *) { #expect(group.feedback.alphaValue == 0) }
        palette.dismiss()
        #expect(button.toolTip == "Open")
        #expect(group.toolTip(forSegment: 0) == "Back" && group.toolTip(forSegment: 1) == "Forward")
        group.mouseMoved(with: move)
        if #available(macOS 26, *) { #expect(group.feedback.alphaValue > 0) }
    }
}
