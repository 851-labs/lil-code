import Foundation
import MisoClient
import Testing

@testable import MisoLive
@testable import MisoSDK

extension MisoAPI.Entry {
    var messageText: String? {
        guard case .message(_, let text, _, _) = kind else { return nil }
        return text
    }

    var userText: String? {
        guard case .message("user", let text, _, _) = kind else { return nil }
        return text
    }

    var replyText: String? {
        guard case .message("assistant", let text, _, _) = kind else { return nil }
        return text
    }
}

struct EntryTests {
    private func messages(_ kinds: [MisoAPI.Entry.Kind]) async throws -> [ConnectedState.Message] {
        let url = try #require(URL(string: "https://example.invalid"))
        let api = MisoAPI(serverURL: url, transport: FeedFixture())
        let page = try await api.readTranscript(id: "visible")
        let entries = kinds.enumerated().map { index, kind in
            MisoAPI.Entry(
                threadID: page.thread.threadID, ownerID: page.thread.ownerID, turnID: page.thread.turnID,
                entryID: "e\(index)", position: UInt64(index + 1), kind: kind)
        }
        let history = FeedTranscript(
            sequence: page.sequence, thread: page.thread, turns: page.turns,
            entries: entries, question: nil, pending: [], before: nil)
        return WorkspaceAccess.messages(history)
    }

    @Test func noticesAndToolOutputStayBetweenTheSurroundingMessages() async throws {
        let file = MisoAPI.Attachment(
            attachmentID: "f", projectID: "p", ownerID: "owner", name: "note.txt", mediaType: "text/plain",
            byteLength: 10)
        let result = try await messages([
            .message(role: "user", text: "Check", phase: nil, attachments: [file]),
            .plan(explanation: nil, steps: [.init(step: "Test", status: "pending")]),
            .message(role: "assistant", text: "Testing", phase: "progress", attachments: []),
            .tool(state: "completed", call: .command(command: "cargo\ntest", exitCode: 0), output: "OK\n"),
            .question(state: "answered", fields: [], answers: []),
            .tool(
                state: "completed", call: .edit(path: "src/main.rs", created: false, added: 3, removed: 1),
                output: nil),
            .compaction(state: "completed"),
            .unknown("future"),
            .message(role: "future", text: "Unknown role", phase: nil, attachments: []),
            .message(role: "assistant", text: "Done", phase: "answer", attachments: []),
        ])
        #expect(
            result == [
                .prompt(id: "e0", text: "Check\nAttachment · note.txt"),
                .notice(id: "entry/e1", text: "Plan updated"),
                .reply(id: "e2", text: "Testing"),
                .tool(id: "e3", summary: "Ran cargo test", output: "OK\n"),
                .notice(id: "entry/e4", text: "Question answered"),
                .tool(id: "e5", summary: "Edited main.rs", output: nil),
                .notice(id: "entry/e6", text: "Context compacted"),
                .notice(id: "entry/e7", text: "Unsupported message"),
                .notice(id: "entry/e8", text: "Unsupported message"),
                .reply(id: "e9", text: "Done"),
            ])
    }

    @Test func unavailableToolDetailsUseShortLabels() async throws {
        let calls: [MisoAPI.ToolCall] = [
            .command(command: nil, exitCode: nil), .read(path: nil), .list(path: nil),
            .search(query: nil, scope: nil), .edit(path: nil, created: nil, added: nil, removed: nil),
            .other, .list(path: ""), .search(query: "name", scope: "files"),
        ]
        let result = try await messages(calls.map { .tool(state: "completed", call: $0, output: nil) })
        let labels = [
            "Ran a command", "Read a file", "Listed a folder", "Searched", "Edited a file", "Used a tool",
            "Listed project files", "Searched files for name",
        ]
        let expected = labels.enumerated().map { index, label in
            ConnectedState.Message.tool(id: "e\(index)", summary: label, output: nil)
        }
        #expect(result == expected)
    }
}
