import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct MarkdownReuseTests {
    @Test func canonicallyEqualSourceEditsStillUpdateTheExactBytes() throws {
        _ = NSApplication.shared
        let view = MarkdownReply()
        let assets = TranscriptAssets()
        let lead = String(repeating: "hello ", count: 64)
        let left = lead + "é e\u{301}"
        let right = lead + "e\u{301} é"
        #expect(left == right && left.utf8.count == right.utf8.count)
        for source in [left, left, right, right, left, "a", "b"] {
            view.show(source, assets: assets, wraps: [])
            let value = try #require((view.pieces.first as? Reading)?.string)
            #expect(value.utf8.elementsEqual(source.utf8))
        }
    }

    @Test func streamingKeepsTheFormattedRunUntilItsAssetsChange() throws {
        _ = NSApplication.shared
        let transcript = Transcript()
        let host = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 800, height: 530), styleMask: [.titled], backing: .buffered,
            defer: false)
        host.isReleasedWhenClosed = false
        host.contentView = transcript
        defer { host.close() }
        transcript.layoutSubtreeIfNeeded()
        var reads = 0
        transcript.assets.images["map"] = {
            reads += 1
            return nil
        }
        let lead = "See [map](asset:map) and **text**.\n\n~~~swift\nlet value = 1"
        let prompt = Entry(.prompt("Show a map."), turn: .init(outcome: .running))
        var chat = Conversation(
            project: "Test", title: "Map", entries: [prompt, Entry(.reply(lead))], phase: .streaming)
        transcript.show(chat)
        let id = try #require(transcript.rows.last?.id)
        let reply = try #require(transcript.views[id] as? MarkdownReply)
        let first = try #require(reply.pieces.first as? Reading)
        let storage = try #require(first.textStorage)
        let icon = try #require(storage.attribute(.attachment, at: 4, effectiveRange: nil) as? NSTextAttachment)
        let range = NSRange(location: 0, length: 3)
        first.setSelectedRange(range)
        let panel = try #require(reply.pieces.last as? BlockRow)
        for tail in ["2", "23\n~~~\n\nMore", "23\n~~~\n\nMore **text**"] {
            chat.entries[1].block = .reply(lead + tail)
            transcript.show(chat)
            #expect(reply.pieces.first === first && reply.pieces[1] === panel)
            #expect(storage.attribute(.attachment, at: 4, effectiveRange: nil) as? NSTextAttachment === icon)
            #expect(first.selectedRange() == range)
        }
        #expect(panel.body.string == "let value = 123")
        #expect((reply.pieces.last as? Reading)?.string == "More text")
        transcript.assets.images = [:]
        #expect(first.string == "See map and text.")
        #expect(storage.attribute(.link, at: 4, effectiveRange: nil) == nil)
        #expect(reads == 0)
    }

    @Test func editsAndReflowMatchIndependentRenders() throws {
        _ = NSApplication.shared
        let view = MarkdownReply()
        let assets = TranscriptAssets()
        let lead = "**One** 👋\n\n~~~swift\nlet x = 1\n~~~\n\n"
        let fence = "\n\n~~~text\n" + String(repeating: "wide ", count: 30) + "\n~~~\n\n"
        let body = lead + "[guide][ref]" + fence
        let edits = [
            body, body + "[ref]: https://example.org/a", body + "[ref]: https://example.org/b",
            lead + "guide" + fence + "Tail", lead + "*guide*" + fence, lead + "### guide" + fence,
            lead + "- [x] guide" + fence, lead + "- [ ] guide" + fence, lead + "> guide" + fence,
            lead + "a | b\n---|---\n1 | 2" + fence, lead + "Å" + fence, lead + "\u{212B}" + fence,
            lead + "guide\n\nNow part of the same paragraph group.", lead, "~~~text\n", "plain", "",
        ]
        for (i, source) in (edits + edits.reversed()).enumerated() {
            let width: CGFloat = i.isMultiple(of: 3) ? 325 : 736
            let wraps: Set<Int> = i.isMultiple(of: 4) ? [3] : []
            view.show(source, assets: assets, wraps: wraps, streaming: true)
            let fresh = MarkdownReply()
            fresh.show(source, assets: assets, wraps: wraps)
            #expect(view.arrange(width: width) == fresh.arrange(width: width))
            try #require(view.pieces.count == fresh.pieces.count)
            for (current, expected) in zip(view.pieces, fresh.pieces) {
                #expect(current.frame == expected.frame)
                #expect((current as? BlockRow)?.wrapped == (expected as? BlockRow)?.wrapped)
                let a = try #require((current as? BlockRow)?.body ?? current as? Reading)
                let b = try #require((expected as? BlockRow)?.body ?? expected as? Reading)
                #expect(a.string.utf8.elementsEqual(b.string.utf8))
                let expected = b.attributedString()
                if expected.length > 0,
                    let style = expected.attribute(.paragraphStyle, at: 0, effectiveRange: nil)
                        as? NSParagraphStyle,
                    style.textBlocks.first is NSTextTableBlock
                {
                    // Separate table objects compare by identity. Their rich text
                    // must still carry the same cells, dimensions and formatting.
                    let range = NSRange(location: 0, length: expected.length)
                    let rtf = try #require(expected.rtf(from: range, documentAttributes: [:]))
                    #expect(a.attributedString().rtf(from: range, documentAttributes: [:]) == rtf)
                } else {
                    #expect(a.attributedString().isEqual(to: expected))
                }
            }
        }
    }

    @Test func cancelledParseCannotRestoreAnEarlierGrant() async throws {
        _ = NSApplication.shared
        let reply = MarkdownReply()
        var assets = TranscriptAssets()
        assets.files["map"] = "Local preview"
        let lead = "[map](document:map)\n\n~~~swift\nlet x = 1\n~~~\n\n"
        let long = String(repeating: "word ", count: 3_500)
        reply.show(lead, assets: assets, wraps: [], streaming: true)
        let prose = try #require(reply.pieces.first as? Reading)
        #expect(prose.textStorage?.attribute(.link, at: 0, effectiveRange: nil) as? String == "document:map")
        assets.files = [:]
        reply.show(lead + long + "outdated", assets: assets, wraps: [], streaming: true)
        reply.show(lead + "short", assets: assets, wraps: [], streaming: true)
        #expect(prose.textStorage?.attribute(.link, at: 0, effectiveRange: nil) == nil)
        reply.show(lead + long + "latest", assets: assets, wraps: [], streaming: true)
        try await eventually { (reply.pieces.last as? Reading)?.string.hasSuffix("latest") == true }
        #expect(prose.textStorage?.attribute(.link, at: 0, effectiveRange: nil) == nil)
    }
}
