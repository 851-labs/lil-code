import AppKit
import LilCodeUI
import Testing

@testable import LilCodeClient

@MainActor
struct MarkdownLinkTests {
    @Test func transcriptTextCannotSetTheCursorThroughAnOpenPicker() throws {
        _ = NSApplication.shared
        let original = NSCursor.current
        defer { original.set() }
        let window = NSWindow(
            contentRect: .init(x: 0, y: 0, width: 500, height: 300), styleMask: .titled,
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let root = Surface()
        window.contentView = root
        let text = Reading()
        let box = ComboBox("Access", placeholder: "Search access levels…")
        box.update([ComboOption("none", "No project access")], selected: "none")
        root.add(text, box)
        text.frame = root.bounds
        text.string = String(repeating: "Text behind the picker\n", count: 18)
        box.place(12, 12, 170, 26)
        box.performClick(nil)
        window.layoutIfNeeded()
        let location = box.panel.convert(NSPoint(x: 9, y: 35), to: nil)
        let event = try #require(
            NSEvent.enterExitEvent(
                with: .cursorUpdate, location: location, modifierFlags: [], timestamp: 1,
                windowNumber: window.windowNumber, context: nil, eventNumber: 1, trackingNumber: 0, userData: nil))
        #expect(!text.receivesHover(at: location))
        NSCursor.arrow.set()
        text.cursorUpdate(with: event)
        #expect(NSCursor.current == .arrow)
        box.dismiss()
        #expect(text.receivesHover(at: location))
        text.cursorUpdate(with: event)
        #expect(NSCursor.current == .iBeam)
    }

    @Test func hoverFollowsTheWholeWrappedLinkAndClearsWhenCoveredOrReused() throws {
        _ = NSApplication.shared
        let previousCursor = NSCursor.current
        defer { previousCursor.set() }
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 580, height: 480), styleMask: .titled,
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let root = Surface()
        let reply = MarkdownReply()
        let palette = CommandPalette()
        window.contentView = root
        root.add(reply, palette)
        palette.frame = root.bounds
        reply.show(
            "🌊 [A walk **along** the winding river bank](https://example.org) and [map](asset:map)",
            assets: .init(images: ["map": { nil }]), wraps: [])
        let h = reply.arrange(width: 135)
        reply.place(40, 60, 135, h)
        window.layoutIfNeeded()
        let reading = try #require(reply.pieces.first as? Reading)
        let manager = try #require(reading.layoutManager)
        let container = try #require(reading.textContainer)
        let storage = try #require(reading.textStorage)
        let string = reading.string as NSString
        let first = string.range(of: "A walk")
        let last = string.range(of: "bank")
        let map = string.range(of: "map")
        let icon = string.range(of: "\u{fffc}")
        let selection = string.range(of: "along")
        reading.setSelectedRange(selection)
        #expect(reading.linkTextAttributes?[.cursor] as? NSCursor == NSCursor.pointingHand)

        func rect(_ range: NSRange) -> NSRect {
            let glyphs = manager.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
            return manager.boundingRect(forGlyphRange: glyphs, in: container)
        }
        func hover(_ range: NSRange, x: CGFloat? = nil) throws {
            let box = rect(range)
            let point = NSPoint(x: x ?? box.midX, y: box.midY)
            let event = try #require(
                NSEvent.mouseEvent(
                    with: .mouseMoved, location: reading.convert(point, to: nil),
                    modifierFlags: [], timestamp: 1, windowNumber: window.windowNumber,
                    context: nil, eventNumber: 1, clickCount: 0, pressure: 0))
            reading.mouseMoved(with: event)
            let cursor = try #require(
                NSEvent.enterExitEvent(
                    with: .cursorUpdate, location: event.locationInWindow, modifierFlags: [], timestamp: 1,
                    windowNumber: window.windowNumber, context: nil, eventNumber: 1,
                    trackingNumber: 0, userData: nil))
            reading.cursorUpdate(with: cursor)
        }
        func underlined(_ range: NSRange) -> Bool {
            manager.temporaryAttribute(.underlineStyle, atCharacterIndex: range.location, effectiveRange: nil)
                as? Int == NSUnderlineStyle.single.rawValue
        }
        #expect(rect(first).midY < rect(last).midY)
        try hover(last)
        #expect(NSCursor.current == .pointingHand)
        #expect(underlined(first) && underlined(selection) && underlined(last) && !underlined(map))
        #expect(storage.attribute(.underlineStyle, at: first.location, effectiveRange: nil) == nil)
        try hover(icon)
        #expect(underlined(map) && !underlined(first))
        try hover(map, x: 134)
        #expect(NSCursor.current != .pointingHand)
        #expect(!underlined(map))
        try hover(first)
        #expect(underlined(first))
        palette.present([PaletteAction("New", icon: "plus", run: {})])
        #expect(!underlined(first))
        NSCursor.arrow.set()
        try hover(first)
        #expect(!underlined(first) && NSCursor.current == .arrow)
        palette.dismiss()
        try hover(first)
        #expect(underlined(first) && reading.selectedRange() == selection)
        reply.show("Replacement text", assets: .init(), wraps: [])
        #expect(reply.pieces.first === reading && !underlined(first))
    }

    @Test func tabReturnAndClicksRespectTheSameDestinations() throws {
        _ = NSApplication.shared
        let reply = MarkdownReply()
        let url = "https://example.org/river"
        let note = "document:notes"
        var assets = TranscriptAssets(files: ["notes": "Sample"])
        var opened = [URL]()
        assets.openWeb = { opened.append($0) }
        var activated = [String]()
        reply.open = { link, sender in
            activated.append(link)
            assets.open(link, from: sender)
        }
        reply.show("[Web](\(url)) [Notes](\(note)) [Blocked](file:///example)", assets: assets, wraps: [])
        _ = reply.arrange(width: 320)
        let reading = try #require(reply.pieces.first as? Reading)
        let string = reading.string as NSString
        func key(_ code: UInt16, _ value: String, _ modifiers: NSEvent.ModifierFlags = []) throws {
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: modifiers,
                    timestamp: 1, windowNumber: 0, context: nil, characters: value,
                    charactersIgnoringModifiers: value,
                    isARepeat: false, keyCode: code))
            reading.keyDown(with: event)
        }
        #expect(activated.isEmpty && opened.isEmpty)
        try key(48, "\t")
        #expect(reading.selectedRange() == string.range(of: "Web"))
        try key(36, "\r")
        try key(48, "\t")
        #expect(reading.selectedRange() == string.range(of: "Notes"))
        try key(48, "\t", .shift)
        #expect(reading.selectedRange() == string.range(of: "Web"))
        reading.clicked(onLink: url, at: 1)
        #expect(activated == [url, url])
        #expect(assets.destination(note) == .file("notes"))
        assets.files.removeAll()
        for value in [note, "file:///example", "javascript:alert(0)", "asset:unknown"] {
            #expect(assets.destination(value) == nil)
            assets.open(value, from: reading)
        }
        #expect(opened.map(\.absoluteString) == [url, url])
    }
}
