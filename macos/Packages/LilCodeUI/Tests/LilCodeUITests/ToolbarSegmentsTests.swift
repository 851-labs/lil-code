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
        #expect(light.alphaValue == 0)
        group.update(back: true, forward: false)
        #expect(light.alphaValue > 0 && light.frame.midX == 18.5)
        group.mouseMoved(with: try event(.mouseMoved, 52))
        #expect(light.alphaValue == 0)
        group.update(back: true, forward: true)
        #expect(light.alphaValue > 0 && light.frame.midX == 55.5)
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
        #expect(light.alphaValue == 0)
        #expect(!window.isVisible)
    }
}
