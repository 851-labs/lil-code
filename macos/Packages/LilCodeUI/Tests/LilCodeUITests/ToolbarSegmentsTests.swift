import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct ToolbarSegmentsTests {
    @Test func onlyEnabledSegmentsLightUpAndAppKitDispatchesThePress() throws {
        guard #available(macOS 26, *) else { return }
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 260, height: 90),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let group = HistoryButtons("History", back: "Back", forward: "Forward")
        let glass = group.glassView()
        window.contentView?.addSubview(glass)
        window.layoutIfNeeded()
        let light = group.feedback
        let divider = try #require(group.divider)
        #expect(glass.bounds.size == CGSize(width: 73, height: 36))
        #expect(divider.frame == CGRect(x: 36, y: 8, width: 1, height: 20))
        #expect(divider.isDescendant(of: glass) && !divider.isAccessibilityElement())
        #expect(group.controlSize == .regular && !divider.isHidden)
        #expect(group.segmentStyle == .roundRect)
        for (index, name) in ["Back", "Forward"].enumerated() {
            let image = try #require(group.image(forSegment: index))
            #expect(image.size == CGSize(width: 18, height: 18))
            #expect(group.imageScaling(forSegment: index) == .scaleNone)
            #expect(group.toolTip(forSegment: index) == name)
        }
        var brightness = [CGFloat]()
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let mode = try #require(NSAppearance(named: appearance))
            mode.performAsCurrentDrawingAppearance {
                if let color = divider.fill.usingColorSpace(.genericGray) {
                    brightness.append(color.whiteComponent)
                }
            }
        }
        try #require(brightness.count == 2)
        #expect(brightness[1] - brightness[0] > 0.5)
        #expect(light.isDescendant(of: glass) && !light.isAccessibilityElement())
        #expect(group.trackingMode == .momentary && group.segmentCount == 2)
        func event(_ type: NSEvent.EventType, _ x: CGFloat) throws -> NSEvent {
            try #require(
                NSEvent.mouseEvent(
                    with: type, location: group.convert(CGPoint(x: x, y: 18), to: nil),
                    modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        }
        group.mouseMoved(with: try event(.mouseMoved, 10))
        #expect(light.alphaValue == 0 && !divider.isHidden)
        group.update(back: true, forward: false)
        #expect(light.alphaValue > 0 && light.frame == CGRect(x: 4, y: 4, width: 30, height: 28))
        #expect(divider.isHidden)
        group.mouseMoved(with: try event(.mouseMoved, 52))
        #expect(light.alphaValue == 0 && !divider.isHidden)
        group.update(back: true, forward: true)
        #expect(light.alphaValue > 0 && light.frame == CGRect(x: 39, y: 4, width: 30, height: 28))
        #expect(divider.isHidden)
        let exit = try #require(
            NSEvent.enterExitEvent(
                with: .mouseExited, location: group.convert(CGPoint(x: 80, y: 18), to: nil),
                modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                trackingNumber: 0, userData: nil))
        group.mouseExited(with: exit)
        #expect(!divider.isHidden && light.alphaValue == 0)
        group.mouseMoved(with: try event(.mouseMoved, 52))
        let hover = light.alphaValue
        var invoked = [Int]()
        group.navigate = { direction in
            #expect(light.alphaValue > hover)
            invoked.append(direction)
        }
        let buttons = try #require(group.cell?.accessibilityChildren() as? [NSAccessibilityProtocol])
        try #require(buttons.count == 2)
        for (index, x) in [CGFloat(10), 54].enumerated() {
            group.trackPress(try event(.leftMouseDown, x)) {
                #expect(light.alphaValue > hover)
                _ = buttons[index].accessibilityPerformPress()
            }
            #expect(light.alphaValue <= hover)
        }
        #expect(invoked == [-1, 1])
        group.mouseMoved(with: try event(.mouseMoved, 20))
        group.isEnabled = false
        #expect(light.alphaValue == 0 && !divider.isHidden)
        #expect(!window.isVisible)
    }
}
