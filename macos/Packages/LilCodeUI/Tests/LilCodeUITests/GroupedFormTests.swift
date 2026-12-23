import AppKit
import Testing

@testable import LilCodeUI

@MainActor
struct GroupedFormTests {
    @Test func sectionsMeasureWrappedTextAndKeepNativeControlTargets() throws {
        _ = NSApplication.shared
        let toggle = NSSwitch()
        let button = ActionButton("", "Change")
        var clicks = 0
        button.invoke = { clicks += 1 }
        let section = GroupedForm.Section(
            "Appearance",
            rows: [
                .init("Animate transitions when opening and closing the sidebar", trailing: toggle),
                .init("Account", trailing: button),
            ], footer: "Animations also follow the Reduce Motion setting in macOS.")
        let second = GroupedForm.Section("Project", rows: [.init("Location", value: "This Mac")])
        let form = GroupedForm([section, second])
        #expect(form.height(for: 250) > form.height(for: 570))
        for width: CGFloat in [250, 570, 250] {
            form.place(0, 0, width, form.height(for: width))
            form.layoutSubtreeIfNeeded()
            #expect(second.frame.maxY == form.bounds.maxY)
            #expect(section.frame.maxY < second.frame.minY)
            let body = try #require(toggle.superview)
            let fields = body.subviews.compactMap { $0 as? NSTextField }
            try #require(fields.count == 2)
            for (field, control) in zip(fields, [toggle as NSView, button]) {
                #expect(field.frame.maxX < control.frame.minX)
                #expect(body.bounds.contains(control.frame))
                #expect(abs(field.frame.midY - control.frame.midY) <= 1)
            }
            #expect(fields[0].frame.maxY < fields[1].frame.minY)
        }
        section.header = "Current thread"
        let heading = try #require(section.subviews.compactMap { $0 as? NSTextField }.first)
        #expect(heading.stringValue == "Current thread")
        button.performClick(nil)
        #expect(clicks == 1)
    }

    @Test func emptyHeaderAndFooterDoNotReserveSpace() {
        _ = NSApplication.shared
        let group = GroupedForm.Section("", rows: [.init("Key", value: "⌘K")])
        let form = GroupedForm([group])
        #expect(form.height(for: 320) == 38)
        group.header = "Shortcuts"
        #expect(form.height(for: 320) == 65)
    }
}
