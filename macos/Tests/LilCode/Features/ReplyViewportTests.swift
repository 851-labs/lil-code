import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct ReplyViewportTests {
    private let source = (0..<72).map { i in
        "Answer **\(i)**\n\n~~~swift\nlet value = \(i)\n~~~\n\n"
    }.joined()

    @Test func longReplyKeepsViewsNearTheReaderAndTargetsTheOriginalFence() throws {
        _ = NSApplication.shared
        let row = MarkdownReply()
        row.viewport = .bottom(510)
        let assets = TranscriptAssets()
        row.show(source, assets: assets, wraps: [])
        let bottom = row.arrange(width: 572)
        #expect(row.pieceCount == 144 && row.pieces.count < 18)
        let tail = try #require(row.piece(at: 143) as? BlockRow)
        #expect(row.pieces.last === tail && tail.frame.maxY == bottom)
        #expect(tail.body.string == "let value = 71")
        let index = 57
        let position = row.origin(of: index) + 8
        row.viewport = .reading(y: position, height: 460, bookmark: nil)
        _ = row.arrange(width: 572)
        #expect(row.pieces.count < 18 && tail.superview == nil)
        let code = try #require(row.piece(at: index) as? BlockRow)
        #expect(code.body.string == "let value = 28")
        #expect(position + row.adjustment == code.frame.minY + 8)
        var wrapped: Int?
        row.wrap = { wrapped = $0 }
        code.toggleWrap()
        #expect(wrapped == index)
        row.show(source, assets: assets, wraps: [index], streaming: true)
        _ = row.arrange(width: 465)
        #expect(row.piece(at: index) === code && code.wrapped)
        #expect(row.pieces.compactMap { $0 as? BlockRow }.filter(\.wrapped).count == 1)
        for (before, after) in zip(row.pieces, row.pieces.dropFirst()) {
            #expect(after.frame.minY == before.frame.maxY + 18)
        }
    }

    @Test func switchingAwayAndBackRestoresTheSameVisibleText() throws {
        _ = NSApplication.shared
        let view = Transcript()
        view.frame = NSRect(x: 0, y: 0, width: 810, height: 540)
        view.layoutSubtreeIfNeeded()
        let thread = Conversation(project: "A", title: "Long reply", entries: [Entry(.reply(source))])
        view.show(thread)
        let first = try #require(view.views.values.first as? MarkdownReply)
        let destination = first.frame.minY + first.origin(of: 51) + 9
        view.scroll.contentView.scroll(to: CGPoint(x: 0, y: destination))
        let saved = try #require(view.anchor?.piece)
        #expect(saved.index == 51 && saved.offset == 9)
        view.show(Conversation(project: "B", title: "Other", entries: [Entry(.reply("Other answer"))]))
        view.show(thread)
        let restored = try #require(view.anchor?.piece)
        #expect(saved.index == restored.index && saved.offset == restored.offset)
        let current = try #require(view.views.values.first as? MarkdownReply)
        let panel = try #require(current.piece(at: 51) as? BlockRow)
        #expect(panel.body.string == "let value = 25")
        #expect(view.scroll.documentVisibleRect.minY == current.frame.minY + panel.frame.minY + 9)
    }

    @Test func largeBackgroundParseKeepsTheBookmarkAcrossAThreadSwitch() async throws {
        _ = NSApplication.shared
        let view = Transcript()
        view.frame = NSRect(x: 0, y: 0, width: 810, height: 540)
        view.layoutSubtreeIfNeeded()
        let reply = String(repeating: source, count: 9)
        let thread = Conversation(project: "A", title: "Large reply", entries: [Entry(.reply(reply))])
        func active() -> MarkdownReply? { view.views.values.first as? MarkdownReply }
        view.show(thread)
        try await eventually { active()?.pieceCount == 144 * 9 }
        let first = try #require(active())
        let destination = first.frame.minY + first.origin(of: 901) + 7
        view.scroll.contentView.scroll(to: CGPoint(x: 0, y: destination))
        let saved = try #require(view.anchor?.piece)
        #expect(saved.index == 901 && saved.offset == 7)
        view.show(nil)
        view.show(thread)
        try await eventually { active()?.pieceCount == 144 * 9 }
        let restored = try #require(view.anchor?.piece)
        #expect(restored.index == saved.index && restored.offset == saved.offset)
        let current = try #require(active())
        #expect(current.pieces.count < 18)
        #expect((current.piece(at: 901) as? BlockRow)?.body.string == "let value = 18")
    }

    @Test func lateReferenceDefinitionsAndStreamingReplacementsInvalidateTheRightChunks() throws {
        _ = NSApplication.shared
        let row = MarkdownReply()
        let assets = TranscriptAssets()
        let link = "[details][id]\n\n"
        row.viewport = .reading(y: 0, height: 560, bookmark: nil)
        row.show(link + source, assets: assets, wraps: [], streaming: true)
        _ = row.arrange(width: 620)
        let text = try #require(row.piece(at: 0) as? Reading)
        #expect(text.string.hasPrefix("[details]"))
        let range = NSRange(location: 0, length: 6)
        text.setSelectedRange(range)
        row.show(link + source + "[id]: https://example.org\n", assets: assets, wraps: [], streaming: true)
        _ = row.arrange(width: 620)
        #expect(row.piece(at: 0) === text && text.selectedRange() == range)
        let storage = try #require(text.textStorage)
        #expect(storage.attribute(.link, at: 0, effectiveRange: nil) as? String == "https://example.org")
        row.show("Done.", assets: assets, wraps: [])
        _ = row.arrange(width: 620)
        #expect(row.pieces.count == 1 && text.string == "Done.")
        #expect(row.piece(at: 1) == nil && row.subviews.count == 1)
    }
}
