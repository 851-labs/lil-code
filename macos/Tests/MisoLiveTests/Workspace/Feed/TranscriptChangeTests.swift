import Foundation
import Testing

@testable import MisoLive
@testable import MisoSDK

struct TranscriptChangeTests {
    private func history(title: String = "Original") async throws -> FeedTranscript {
        let fixture = FeedFixture([.init(title: title)])
        let api = MisoAPI(serverURL: try #require(URL(string: "https://example.invalid")), transport: fixture)
        return try await FeedTranscript(head: api.readTranscript(id: "visible"), history: nil)
    }

    private func text(_ value: String, offset: UInt64, id: String = "new", position: UInt64 = 2) -> MisoAPI.Change
    {
        .text(
            .init(
                threadID: "visible", ownerID: "owner", turnID: "u2", entryID: id, position: position,
                offset: offset, text: value, phase: "progress"))
    }

    @Test func utf8OffsetsDuplicatesReplacementsAndGaps() async throws {
        let original = try await history()
        let piece = text("é🍣", offset: 0)
        let first = try original.applying([piece, piece, text("!", offset: 6)])
        #expect(first.entries.compactMap(\.replyText) == ["Original", "é🍣!"])
        #expect(try first.applying([piece, text("!", offset: 6)]) == first)
        #expect(throws: MisoAPI.Failure.invalidResponse) { try first.applying([text("gap", offset: 8)]) }
        let replacement = MisoAPI.Entry(
            threadID: "visible", ownerID: "owner", turnID: "u2", entryID: "new", position: 2,
            kind: .message(role: "assistant", text: "Final", phase: "answer", attachments: []))
        let final = try first.applying([.entry(replacement), .entry(replacement)])
        #expect(final.entries.count == 2 && final.entries.last == replacement)
        #expect(try final.applying([.removed(kind: "entry", id: "new")]) == original)
    }

    @Test func laterPageAlreadyContainsTextFromQueuedGroups() async throws {
        let page = try await history(title: "é🍣")
        let replay = [
            text("é", offset: 0, id: "item2", position: 1), text("🍣", offset: 2, id: "item2", position: 1),
        ]
        #expect(try page.applying(replay) == page)
        let next = try page.applying(replay + [text("!", offset: 6, id: "item2", position: 1)])
        #expect(next.entries.compactMap(\.replyText) == ["é🍣!"])
    }

    @Test func groupedTurnsEntriesAndRemovalKeepConversationOrder() async throws {
        let page = try await history()
        let earlier = MisoAPI.Turn(
            threadID: "visible", ownerID: "owner", turnID: "u1", number: 1, startedAt: 1, finishedAt: 2,
            access: "read", status: "completed", error: nil)
        let entry = MisoAPI.Entry(
            threadID: "visible", ownerID: "owner", turnID: "u1", entryID: "first", position: 3,
            kind: .message(role: "user", text: "Prompt", phase: nil, attachments: []))
        let grouped = try page.applying([
            .entry(entry), text("later", offset: 0, id: "later", position: 5),
            .turn(earlier), text("now", offset: 0), .turn(earlier),
        ])
        #expect(grouped.turns.map(\.number) == [1, 2])
        #expect(grouped.entries.map(\.entryID) == ["first", "item2", "new", "later"])
        let removed = try grouped.applying([.removed(kind: "turn", id: "u2")])
        #expect(removed.turns == [earlier] && removed.entries == [entry])
        #expect(page.turns.count == 1 && page.entries.count == 1)
    }

    @Test func foreignOwnersAndAttachmentsCannotEnterHistory() async throws {
        let page = try await history()
        let file = MisoAPI.Attachment(
            attachmentID: "f", projectID: "outside", ownerID: "owner", name: "doc", mediaType: "text/plain",
            byteLength: 1)
        for owner in ["other", "owner"] {
            let entry = MisoAPI.Entry(
                threadID: "visible", ownerID: owner, turnID: "u2", entryID: "new", position: 2,
                kind: .message(role: "user", text: "", phase: nil, attachments: owner == "owner" ? [file] : []))
            #expect(throws: MisoAPI.Failure.invalidResponse) { try page.applying([.entry(entry)]) }
        }
    }

    @Test func moveProjectsAsOneGroupRemoveDescendantsAndReset() async throws {
        let page = try await history()
        func project(_ id: String) -> MisoAPI.Project {
            .init(projectID: id, name: id, path: nil, trusted: true)
        }
        let start = MisoAPI.Workspace(
            cursor: "start", projects: ["a", "b", "p", "c", "d"].map(project),
            accounts: [], agents: [], threads: [page.thread], sidebar: nil)
        let result = try #require(
            try start.applying(
                .saved(
                    cursor: "next",
                    changes: [
                        .project(project("c"), position: 1), .project(project("a"), position: 3),
                        .removed(kind: "project", id: "p"),
                    ])))
        #expect(result.projects.map(\.projectID) == ["b", "c", "d", "a"])
        #expect(result.cursor == "next" && result.threads.isEmpty)
        #expect(try result.applying(.reset) == nil)
        #expect(
            try start.applying(.saved(cursor: "x", changes: [.removed(kind: "account", id: "a")]))?.threads == [])
    }
}
