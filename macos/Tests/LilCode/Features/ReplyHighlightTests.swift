import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient

@MainActor
@Suite(.dependency(\.uuid, .incrementing))
struct ReplyHighlightTests {
    private func color(_ row: BlockRow, _ text: String) throws -> NSColor {
        let range = (row.body.string as NSString).range(of: text)
        try #require(range.location != NSNotFound)
        return try #require(
            row.body.textStorage?.attribute(.foregroundColor, at: range.location, effectiveRange: nil) as? NSColor)
    }

    @Test func mixedFencesLeaveRawProseAndMarkersUntouched() throws {
        _ = NSApplication.shared
        let row = BlockRow()
        let text = """
            [Example](https://example.com) 🌱 e\u{301}
            ```swift title
            let x = 42 // café
            ```

            > ~~~python
            > print("東京")
            > ~~~
            - Next
            ```unrecognized
            let plain = 123
            ```
            <em class="prose">More</em>
            """
        row.show(.reply(text), expanded: false)
        #expect(row.body.string.utf8.elementsEqual(text.utf8))
        for raw in ["[", "```swift", "> ~~~", "~~~python", "- Next", "123", "<em", "prose"] {
            #expect(try color(row, raw) == .textColor)
        }
        #expect(try color(row, "let x") == .systemPink)
        #expect(try color(row, "42") == .systemBlue)
        #expect(try color(row, "café") == .secondaryLabelColor)
        #expect(try color(row, "print") == .systemPurple)
        #expect(try color(row, "東京") == .systemRed)
        #expect(
            row.body.textStorage?.attribute(.font, at: 0, effectiveRange: nil) as? NSFont == row.body.textStorage?
                .attribute(.font, at: (text as NSString).range(of: "let x").location, effectiveRange: nil)
                as? NSFont)
    }

    @Test func openFencesAndExactUnicodeSurviveReplacement() throws {
        _ = NSApplication.shared
        let row = BlockRow()
        for tag in ["js", "ts", "swift", "rust", "python"] {
            let before = "café\r\n~~~\(tag)\r\nvalue = \"🍊\""
            let text = "cafe\u{301}\r\n~~~\(tag)\r\nvalue = \"🍊\""
            #expect(!Block.reply(text).matchesForDisplay(.reply(before)))
            row.show(.reply(before), expanded: false)
            row.show(.reply(text), expanded: false)
            #expect(row.body.string.utf8.elementsEqual(text.utf8))
            #expect(try color(row, "🍊") == .systemRed)
        }
        row.show(.reply("~~~~js\nconst a = 1;\n~~~\nconst b = 2;\n~~~~\n[link](url)"), expanded: false)
        #expect(try color(row, "2;") == .systemBlue)
        #expect(try color(row, "[link") == .textColor)
    }

    @Test func prosePromptsAndDisabledLanguagesStayPlain() throws {
        _ = NSApplication.shared
        let row = BlockRow()
        for text in [
            "```adoc\nlet x = 42\n```", "~~~\nlet x = 42\n~~~", "Example ```let x = 42```",
            "\\```swift\nlet x = 42", "let x = 42", "`let x = 42`",
        ] {
            row.show(.reply(text), expanded: false)
            #expect(try color(row, "42") == .textColor)
        }
        row.show(.prompt("```swift\nlet x = 42\n```"), expanded: false)
        #expect(try color(row, "42") == .textColor)
    }

    @Test func markerProbeHandlesEveryAlignmentAndRejectsOversizeReplies() {
        for prefix in ["", "x", "🌱e", "xyz", "abcde", "~~`", "`~`~", "京"] {
            for marker in ["```", "~~~"] {
                #expect(ReplyFences.possible(in: prefix + marker))
                #expect(ReplyFences.possible(in: prefix + marker + "swift"))
            }
        }
        for plain in ["", "`", "~~", "é``~", "``~~``", "🌱~x~~y"] {
            #expect(!ReplyFences.possible(in: plain))
        }
        #expect(!ReplyFences.possible(in: "~~~swift" + String(repeating: "a", count: 1 << 20)))
    }

    @Test(.timeLimit(.minutes(1))) func largeRepliesPreserveSelectionAndCancelSupersededWork() async throws {
        _ = NSApplication.shared
        let row = BlockRow()
        let text = "~~~js\n" + String(repeating: "const city = \"京都\";\n", count: 120) + "~~~"
        row.show(.reply(text), expanded: false)
        let selection = (text as NSString).range(of: "京都")
        row.body.setSelectedRange(selection)
        try await waitForTextEdit { (try? color(row, "京都")) == .systemRed }
        #expect(row.body.selectedRange() == selection)
        #expect(row.body.string.utf8.elementsEqual(text.utf8))
        row.show(.reply(text + "\nExtra"), expanded: false)
        #expect(try color(row, "京都") == .systemRed)
        #expect(row.body.string == text + "\nExtra")
        #expect(row.body.selectedRange() == selection)
        let edited = "~~~other\n" + String(text.dropFirst(6)) + "\nMore text"
        row.show(.reply(edited), expanded: false)
        #expect(try color(row, "京都") == .textColor)
        #expect(row.body.string == edited)
        await Task.yield()
        row.show(.reply("plain"), expanded: false)
        row.show(.code(file: "main.swift", source: "let n = 3"), expanded: false)
        await Task.yield()
        #expect(row.body.string == "let n = 3")
        #expect(try color(row, "3") == .systemBlue)
    }

    @Test(.timeLimit(.minutes(1))) func streamedDeltasReachTheMountedReply() async throws {
        _ = NSApplication.shared
        let client = ControlledClient()
        let model = ConversationModel(client: client)
        let content = Content(model: model)
        let window = makeWindow(content: content, size: CGSize(width: 1160, height: 780))
        model.draft.text = "Show an example"
        model.perform(.send)
        let input = try #require(client.streams.first)
        defer { input.finish() }
        let opening = "Here is an example.\n```swift\nlet n = 3"
        input.yield(.delta(opening))
        func findReply() -> MarkdownReply? {
            content.transcript.canvas.subviews.compactMap { $0 as? MarkdownReply }.first
        }
        try await waitForTextEdit { (findReply()?.pieces.last as? BlockRow)?.body.string == "let n = 3" }
        let reply = try #require(findReply())
        let row = try #require(reply.pieces.last as? BlockRow)
        #expect((reply.pieces.first as? Reading)?.string == "Here is an example.")
        #expect(try color(row, "let n") == .systemPink)
        let rest = "7\n```\n[More](sample)"
        input.yield(.delta(rest))
        try await waitForTextEdit { (reply.pieces.last as? Reading)?.string == "More" }
        #expect(row.body.string == "let n = 37")
        #expect(try color(row, "37") == .systemBlue)
        #expect(model.current?.entries.last?.block == .reply(opening + rest))
        #expect(!window.isVisible)
    }
}
