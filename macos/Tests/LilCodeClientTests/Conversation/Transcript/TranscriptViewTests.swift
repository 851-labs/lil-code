import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct TranscriptViewTests {
    private func window(_ transcript: Transcript, height: CGFloat = 940) -> NSWindow {
        let host = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 804, height: height), styleMask: [.titled], backing: .buffered,
            defer: false)
        host.isReleasedWhenClosed = false
        host.contentView = transcript
        transcript.layoutSubtreeIfNeeded()
        return host
    }

    @Test func plainMessagesNeedNoCodeToolbarAndRebindingRestoresTheRightControls() {
        _ = NSApplication.shared
        let row = BlockRow()
        row.show(.prompt("Plain"), expanded: false)
        #expect(row.subviews.count == 2)
        #expect(row.body.superview === row && row.panel.superview === row)
        #expect(!row.subviews.contains { $0 is NSButton || $0 is NSScrollView })
        for i in 0..<3 {
            row.setWrapped(i == 1)
            row.show(.code(file: "Sample.swift", source: "let i = \(i)"), expanded: false)
            _ = row.arrange(width: 500)
            #expect(row.codeScroll.documentView === row.body && !row.codeScroll.isHidden)
            #expect(!row.wrap.isHidden && !row.copy.isHidden && row.body.string == "let i = \(i)")
            #expect(row.codeScroll.hasHorizontalScroller == (i != 1))
            #expect(row.subviews.compactMap { $0 as? NSScrollView }.count == 1)
            row.show(.activity(summary: "Looked up a file", detail: "Found it"), expanded: false)
            #expect(row.body.isHidden && row.codeScroll.documentView == nil && row.codeScroll.isHidden)
            #expect(row.subviews.compactMap { $0 as? NSButton }.filter { !$0.isHidden }.count == 1)
            row.show(.prompt("Next"), expanded: false)
            #expect(row.body.superview === row && !row.body.isHidden && row.body.string == "Next")
            #expect(row.subviews.compactMap { $0 as? NSButton }.allSatisfy { $0.isHidden })
        }
    }

    @Test func userMessagesKeepTheirTrailingEdgeAndCenterTheTextAfterReflow() throws {
        _ = NSApplication.shared
        let row = BlockRow()
        for text in [
            "Yes",
            "Can we keep the sidebar open?",
            String(repeating: "Preserve the draft when I switch projects. ", count: 4),
            "Can we test these labels?\n日本語 · 新しい会話\nالعربية · محادثة جديدة\nRomână · Conversație nouă",
        ] {
            row.show(.prompt(text), expanded: false)
            let body = row.body
            let font = try #require(body.textStorage?.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
            #expect(font == .preferredFont(forTextStyle: .body))
            let manager = try #require(body.layoutManager)
            let selection = NSRange(location: 0, length: 3)
            body.setSelectedRange(selection)
            for width: CGFloat in [760, 312, 460, 760] {
                let h = row.arrange(width: width)
                let panel = row.panel.frame
                #expect(panel.maxX == width && panel.height == h)
                #expect(row.panel.cornerRadius == min(22, panel.height / 2, panel.width / 2))
                #expect(panel.contains(body.frame))
                #expect(body.frame.minX - panel.minX == panel.maxX - body.frame.maxX)
                let last = manager.numberOfGlyphs - 1
                let firstBaseline = body.frame.minY + manager.location(forGlyphAt: 0).y
                let lastBaseline =
                    body.frame.minY + manager.location(forGlyphAt: last).y
                    + manager.lineFragmentRect(forGlyphAt: last, effectiveRange: nil).minY
                let above = firstBaseline - font.capHeight
                let below = panel.maxY - (lastBaseline - font.descender)
                #expect(abs(above - below) <= 2)
                #expect(body.selectedRange() == selection)
            }
        }
    }

    private func wheel(x: Int32, y: Int32) throws -> NSEvent {
        let delta = CGEvent(
            scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: y, wheel2: x, wheel3: 0)
        let event = delta.flatMap { NSEvent(cgEvent: $0) }
        return try #require(event)
    }

    @Test func codeAndImageStripsLeaveVerticalScrollingToTheTranscript() throws {
        final class TranscriptPage: NSScrollView {
            var ticks = 0
            override func scrollWheel(with event: NSEvent) { ticks += 1 }
        }

        _ = NSApplication.shared

        let page = TranscriptPage(frame: .init(x: 0, y: 0, width: 360, height: 160))
        let row = BlockRow()
        page.documentView = row
        row.show(.code(file: "Plain text", source: String(repeating: "wide line ", count: 24)), expanded: false)
        row.frame = CGRect(x: 0, y: 0, width: 360, height: row.arrange(width: 360))
        page.layoutSubtreeIfNeeded()
        let strip = ImageStrip()
        row.addSubview(strip)
        for scroll in [row.codeScroll, strip.scroll] {
            #expect(!scroll.hasVerticalScroller && scroll.verticalScrollElasticity == .none)
        }
        try #require(row.body.frame.width > row.codeScroll.contentSize.width)
        row.body.scrollWheel(with: try wheel(x: -60, y: 0))
        #expect(page.ticks == 0)
        row.body.scrollWheel(with: try wheel(x: 1, y: -60))
        strip.scroll.scrollWheel(with: try wheel(x: 0, y: 45))
        #expect(page.ticks == 2)
        row.setWrapped(true)
        _ = row.arrange(width: 360)
        row.body.scrollWheel(with: try wheel(x: -6, y: -3))
        #expect(page.ticks == 3)
        #expect(row.codeScroll.contentView.bounds.minY == 0)
    }

    @Test func promptAndFenceResolveTheirPanelColorsInBothAppearances() throws {
        _ = NSApplication.shared
        let row = BlockRow()
        for block in [Block.prompt("Choose a route"), .code(file: "Plain text", source: "Lake")] {
            row.show(block, expanded: false)
            #expect(!row.panel.isHidden)
            for name in [NSAppearance.Name.aqua, .darkAqua, .aqua] {
                let appearance = try #require(NSAppearance(named: name))
                appearance.performAsCurrentDrawingAppearance {
                    let fill = row.panel.fillColor.usingColorSpace(.sRGB)
                    #expect(fill == NSColor.labelColor.withAlphaComponent(0.05).usingColorSpace(.sRGB))
                    #expect(row.panel.borderWidth == 0)
                }
            }
        }
    }

    @Test func disclosureMovesTheAnswerByTwoLinesAndNineCalls() throws {
        _ = NSApplication.shared
        let prompt = Entry(.prompt("Compare the routes."), turn: .init(outcome: .completed, elapsed: 45))
        let progress = Entry(
            .work(
                .progress(
                    "I’ll compare the trail conditions and check the available transit connections. I’ll also look at trail closures for next weekend."
                )))
        let searches = (1...9).map {
            Entry(.work(.call(ToolCall(.searchWeb("Query \($0)"), detail: "Search \($0)"))))
        }
        let answer = Entry(.reply(String(repeating: "The path passes through the **forest**.\n\n", count: 32)))
        let chat = Conversation(
            project: "Sample", title: "Trails", entries: [prompt, progress] + searches + [answer])
        let view = Transcript()
        let host = window(view)
        view.show(chat)
        view.start(.init(), at: view.rows.first?.id)
        let work = view.rows[1].id
        let result = view.rows[2].id
        let workRow = try #require(view.views[work] as? ToolRow)
        let body = try #require(view.views[result] as? MarkdownReply)
        let prose = try #require(body.pieces.first as? Reading)
        prose.setSelectedRange(NSRange(location: 2, length: 2))
        let start = body.frame.minY
        let headerY = workRow.frame.minY - view.scroll.documentVisibleRect.minY
        #expect(workRow.header.accessibilityLabel() == "Worked for 45s")
        #expect(body.frame.width == 736)
        workRow.header.invoke()
        // The progress paragraph follows the user's font metrics. Its two
        // lines and the summary each add their own height and a 15 pt gap.
        let paragraph = try #require(view.views[view.rows[2].id] as? MarkdownReply)
        let reading = try #require(paragraph.pieces.first as? Reading)
        let manager = try #require(reading.layoutManager)
        var lines = 0
        manager.enumerateLineFragments(forGlyphRange: NSRange(location: 0, length: manager.numberOfGlyphs)) {
            _, _, _, _, _ in lines += 1
        }
        #expect(lines == 2)
        let movement = paragraph.frame.height + 15 + 23 + 15
        #expect(body.frame.minY - start == movement)
        let group = view.rows[3].id
        let summary = try #require(view.views[group] as? ToolRow)
        summary.header.invoke()
        #expect(view.rows.filter { $0.parent == group }.count == 9)
        #expect(body.frame.minY - start == movement + 9 * 33)
        #expect(workRow.frame.minY - view.scroll.documentVisibleRect.minY == headerY)
        #expect(view.views[result] === body)
        #expect(prose.selectedRange() == NSRange(location: 2, length: 2))
        let child = try #require(view.views[view.rows[4].id] as? ToolRow)
        #expect(child.line?.symbol == "magnifyingglass")
        for row in [workRow, summary, child] {
            #expect(row.header.caption.font == ReplyFont.body)
        }
        child.header.invoke()
        #expect(view.views[view.rows[5].id] is ToolDetail)
        host.makeFirstResponder(child.header)
        workRow.header.invoke()
        #expect(host.firstResponder === workRow.header)
        #expect(child.superview == nil && summary.superview == nil)
        #expect(body.frame.minY == start)
        workRow.header.invoke()
        view.show(chat)
        #expect(view.rows[3].expanded == true && view.rows[4].expanded == true)
        let other = Transcript()
        other.show(chat)
        #expect(other.rows[1].expanded == false)
        #expect(!host.isVisible)
    }

    @Test func imageOffsetIsLocalAndSurvivesRemount() throws {
        _ = NSApplication.shared
        let photos = (0..<48).map { ViewedImage(id: "\($0)", name: "Frame \($0)", width: 180, height: 120) }
        var loaded = Set<String>()
        var assets = TranscriptAssets()
        for photo in photos {
            assets.images[photo.id] = {
                loaded.insert(photo.id)
                return NSImage(size: NSSize(width: photo.width, height: photo.height))
            }
        }
        let call = Entry(.work(.call(ToolCall(.images(photos)))))
        var chat = Conversation(
            project: "Sample", title: "Photos",
            entries: [
                Entry(.prompt("Compare them."), turn: .init(outcome: .running, elapsed: 1038)), call,
                Entry(.work(.compaction(.running))),
            ], phase: .streaming)
        let view = Transcript()
        let host = window(view, height: 440)
        view.assets = assets
        view.show(chat)
        let group = view.rows[1].id
        let id = view.rows[2].id
        let strip = try #require(view.views[id] as? ImageStrip)
        #expect(strip.tiles.count <= 8)
        #expect(loaded.count <= 8 && !loaded.contains("47"))
        #expect(view.streaming && view.footer.isHidden)
        #expect(view.latest.frame.maxY == view.bounds.height - 12)
        strip.focus(47)
        #expect(host.firstResponder === strip.tiles[47])
        #expect(loaded.contains("47"))
        let offset = strip.scroll.documentVisibleRect.minX
        #expect(offset > 0)
        view.toggle(group)
        #expect(strip.superview == nil)
        chat.receive(.call(ToolCall(.images(photos + [photos[0]]))), id: call.id)
        view.show(chat)
        #expect(view.views[id] == nil && view.rows[1].expanded == false)
        view.toggle(group)
        let reopened = try #require(view.views[id] as? ImageStrip)
        #expect(reopened.items.count == 49)
        #expect(reopened.scroll.documentVisibleRect.minX == offset)
        #expect(!host.isVisible)
    }
}
