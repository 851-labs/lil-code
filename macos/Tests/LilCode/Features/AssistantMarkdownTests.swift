import AppKit
import Testing

@testable import LilCodeClient

@MainActor
struct AssistantMarkdownTests {
    @Test(arguments: ["Claude Code", "OpenCode", "Codex"])
    func connectedRepliesRenderMarkdownWhileStreamingAndWhenReopened(provider: String) throws {
        _ = NSApplication.shared
        var state = ConnectedState(
            project: "Notes", provider: provider, accountID: "a", accountName: provider,
            subscription: provider != "OpenCode", projectID: "p", projectPath: "/work/Notes")
        let prompt = "Explain **networking**"
        let start = "**Origins (1960s)**\n- Packet switching"
        var thread = ConnectedState.Row(id: "thread", title: "Networks", model: "Default")
        thread.messages = [.prompt(id: "question", text: prompt), .reply(id: "answer", text: start)]
        thread.status = .working
        state.threads = [thread]
        state.selected = thread.id
        let live = ConnectedWindow(state: state)
        defer { live.window.close() }
        live.window.layoutIfNeeded()
        let root = try #require(live.window.contentView as? Content)
        let view = root.transcript
        let question = try #require(view.rows.first?.id)
        let answer = try #require(view.rows.last?.id)
        #expect((view.views[question] as? BlockRow)?.body.string == prompt)
        let reply = try #require(view.views[answer] as? MarkdownReply)
        let prose = try #require(reply.pieces.first as? Reading)
        #expect(prose.string == "Origins (1960s)\n•\tPacket switching")
        let font = try #require(prose.textStorage?.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)
        #expect(NSFontManager.shared.traits(of: font).contains(.boldFontMask))

        let selected = NSRange(location: 0, length: 7)
        prose.setSelectedRange(selected)
        let source = start + "\n- ARPANET\n\n~~~swift\nlet year = 1969\n~~~"
        let complete = ConnectedState.Message.reply(id: "answer", text: source)
        state.threads[0].messages[1] = complete
        live.render(state)
        #expect(prose.string.hasSuffix("•\tARPANET"))
        state.threads[0].status = .idle
        live.render(state)
        #expect(view.views[answer] === reply && reply.pieces.first === prose)
        #expect(prose.selectedRange() == selected)
        #expect((reply.pieces.last as? BlockRow)?.body.string == "let year = 1969")
        #expect(root.model.current?.entries.last?.block == .reply(source))

        // The oldest reply in a page of history can arrive without its prompt.
        state.selected = nil
        live.render(state)
        state.threads[0].messages = [complete]
        state.selected = thread.id
        live.render(state)
        let first = try #require(view.rows.first?.id)
        let reopened = try #require(view.views[first] as? MarkdownReply)
        #expect((reopened.pieces.first as? Reading)?.string == prose.string)
    }
}
