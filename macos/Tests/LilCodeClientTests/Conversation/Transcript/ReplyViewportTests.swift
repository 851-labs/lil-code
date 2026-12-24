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

    @Test func switchingRebindsPlainRowsAndDiscardsUnclaimedViewsBeforeReturning() throws {
        _ = NSApplication.shared
        let view = Transcript()
        view.frame = NSRect(x: 0, y: 0, width: 810, height: 540)
        view.layoutSubtreeIfNeeded()
        func open(_ name: String, _ answer: String) {
            view.show(
                Conversation(
                    project: name, title: name, entries: [Entry(.prompt(name)), Entry(.reply(answer))]))
        }
        open("One", "[Earlier](https://example.org)")
        let first = try #require(view.views.values.compactMap { $0 as? BlockRow }.first)
        let reply = try #require(view.views.values.compactMap { $0 as? MarkdownReply }.first)
        let text = try #require(reply.piece(at: 0) as? Reading)
        let oldIDs = Set(view.views.keys)
        #expect(text.textStorage?.attribute(.link, at: 0, effectiveRange: nil) != nil)
        open("Two", "New **answer**")
        #expect(first.superview === view.canvas && first.body.string == "Two")
        #expect(reply.piece(at: 0) === text && text.string == "New answer")
        #expect(text.textStorage?.attribute(.link, at: 0, effectiveRange: nil) == nil)
        #expect(Set(view.views.keys).isDisjoint(with: oldIDs))
        first.body.setSelectedRange(.init(location: 0, length: 2))
        text.setSelectedRange(.init(location: 1, length: 2))
        open("Three", "Another response")
        #expect(first.superview == nil && reply.superview == nil)
        let current = try #require(view.views.values.compactMap { $0 as? MarkdownReply }.first)
        let body = try #require(current.piece(at: 0) as? Reading)
        #expect(body.string == "Another response" && body.selectedRange().length == 0)
        view.show(nil)
        #expect(view.views.isEmpty)
        #expect(view.canvas.subviews.allSatisfy { !($0 is BlockRow || $0 is MarkdownReply) })
    }

    @Test func newThreadEmptiesAndDetachesReusableTextBeforeAnotherConversation() throws {
        _ = NSApplication.shared
        let transcript = Transcript()
        transcript.frame = NSRect(x: 0, y: 0, width: 810, height: 540)
        transcript.layoutSubtreeIfNeeded()
        func open(_ name: String, _ reply: String) {
            transcript.show(
                Conversation(
                    project: name, title: name,
                    entries: [
                        Entry(.prompt(name), turn: .init(outcome: .completed, elapsed: 2)), Entry(.reply(reply)),
                    ]))
        }
        open("First", "[Earlier](https://example.org)")
        let prompt = try #require(transcript.views.values.compactMap { $0 as? BlockRow }.first)
        let reply = try #require(transcript.views.values.compactMap { $0 as? MarkdownReply }.first)
        let text = try #require(reply.piece(at: 0) as? Reading)
        let actions = try #require(transcript.views.values.compactMap { $0 as? AnswerActions }.first)
        transcript.show(nil)
        #expect(transcript.rows.isEmpty && transcript.mountedCount == 0)
        #expect(prompt.superview == nil && reply.superview == nil && actions.superview == nil)
        #expect(prompt.body.string.isEmpty && text.string.isEmpty && actions.source.isEmpty)
        #expect(reply.pieceCount == 0 && reply.renderedUTF8Count == nil)
        open("Second", "Current **answer**")
        #expect(prompt.superview === transcript.canvas && prompt.body.string == "Second")
        #expect(reply.piece(at: 0) === text && text.string == "Current answer")
        #expect(text.textStorage?.attribute(.link, at: 0, effectiveRange: nil) == nil)
        #expect(actions.superview === transcript.canvas && actions.source == "Current **answer**")
    }

    @Test func answerButtonsFollowTheVisibleReplyAndKeepCopyFeedbackIsolated() throws {
        _ = NSApplication.shared
        let view = Transcript()
        view.frame = NSRect(x: 0, y: 0, width: 810, height: 540)
        view.layoutSubtreeIfNeeded()
        func open(_ name: String) throws -> AnswerActions {
            let prompt = Entry(.prompt("Show " + name), turn: .init(outcome: .completed, elapsed: 1))
            view.show(Conversation(project: name, title: name, entries: [prompt, Entry(.reply(name))]))
            return try #require(view.views.values.compactMap { $0 as? AnswerActions }.first)
        }
        let first = try open("First")
        let second = try open("Second")
        #expect(first === second && second.source == "Second")
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        second.copy.copyText(second.source, name: "Copy answer", to: board)
        #expect(board.string(forType: .string) == "Second" && second.copy.icon == "checkmark")
        let third = try open("Third")
        #expect(second !== third && second.superview == nil)
        #expect(third.copy.icon == "doc.on.doc" && third.source == "Third")
        view.show(nil)
        #expect(third.superview == nil)
    }

    @Test func reusingAMixedReplyRebindsFencesToTheirNewLocations() throws {
        _ = NSApplication.shared
        let view = Transcript()
        view.frame = NSRect(x: 0, y: 0, width: 810, height: 600)
        view.layoutSubtreeIfNeeded()
        func open(_ source: String) throws -> MarkdownReply {
            view.show(Conversation(project: "A", title: "A", entries: [Entry(.reply(source))]))
            return try #require(view.views.values.first as? MarkdownReply)
        }
        let initial = try open("Before\n\n~~~swift\nlet one = 1\n~~~")
        let code = try #require(initial.piece(at: 1) as? BlockRow)
        code.toggleWrap()
        #expect(code.wrapped)
        let changed = try open("~~~rust\nlet two = 2;\n~~~\n\nAfter")
        #expect(changed === initial && changed.piece(at: 0) === code)
        #expect(!code.wrapped && code.body.string == "let two = 2;")
        #expect((changed.piece(at: 1) as? Reading)?.string == "After")
        code.toggleWrap()
        #expect(code.wrapped)
        code.body.setSelectedRange(.init(location: 0, length: 3))
        let next = try open("Next\n\n~~~swift\nlet three = 3\n~~~")
        let replacement = try #require(next.piece(at: 1) as? BlockRow)
        #expect(code.superview == nil && replacement !== code)
        #expect(!replacement.wrapped && replacement.body.string == "let three = 3")
        let last = try open("No code here.")
        #expect(last.pieces.count == 1 && replacement.superview == nil)
        #expect(last.subviews.allSatisfy { !($0 is BlockRow) })
    }

    @Test func oldReplyCannotAppearAsAPlaceholderDuringAnAsynchronousSwitch() throws {
        _ = NSApplication.shared
        let view = Transcript()
        view.frame = NSRect(x: 0, y: 0, width: 810, height: 540)
        view.layoutSubtreeIfNeeded()
        view.show(Conversation(project: "A", title: "A", entries: [Entry(.reply("Previous account"))]))
        let first = try #require(view.views.values.first as? MarkdownReply)
        let large = String(repeating: source, count: 9)
        view.show(Conversation(project: "B", title: "B", entries: [Entry(.reply(large))]))
        let second = try #require(view.views.values.first as? MarkdownReply)
        #expect(first !== second && first.superview == nil)
        #expect(second.pieces.isEmpty)
        view.show(Conversation(project: "C", title: "C", entries: [Entry(.reply("Current account"))]))
        #expect(second.superview == nil)
        let third = try #require(view.views.values.first as? MarkdownReply)
        #expect((third.piece(at: 0) as? Reading)?.string == "Current account")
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
