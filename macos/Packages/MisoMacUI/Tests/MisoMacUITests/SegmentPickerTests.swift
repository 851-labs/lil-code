import AppKit
import Testing

@testable import MisoMacUI

@MainActor
struct SegmentPickerTests {
    @Test func theNativeControlHandlesPressesAndTheSelectionFollowsIt() throws {
        _ = NSApplication.shared
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 500, height: 100),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let picker = SegmentPicker(["Day", "Week", "Month"], selected: 1, name: "Date range")
        window.contentView?.addSubview(picker)
        picker.setFrameSize(picker.intrinsicContentSize)
        window.layoutIfNeeded()

        #expect(picker.cell?.isBordered == true)
        #expect(picker.segmentStyle == .automatic)
        #expect(picker.controlSize == .large)
        #expect(picker.selectedSegmentBezelColor == nil)
        #if compiler(>=6.4)
            if #available(macOS 27, *) { #expect(picker.role == .tabs) }
        #endif
        #expect(picker.accessibilityLabel() == "Date range")
        #expect(!picker.refusesFirstResponder)
        #expect(picker.trackingMode == .selectOne && picker.selectedSegment == 1)
        let buttons = try #require(picker.cell?.accessibilityChildren() as? [NSAccessibilityProtocol])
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
            #expect(hit === picker || hit.isDescendant(of: picker))
            _ = buttons[index].accessibilityPerformPress()
            window.layoutIfNeeded()
            #expect(picker.selectedSegment == index)
        }
        #expect(changes == [2, 0, 1])
    }
}
