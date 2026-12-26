import Foundation
import MisoSDK
import Testing

@testable import MisoLive

/// Run with MISO_TEST_HELPER set to the absolute path of a local Rust miso executable.
@Suite(.enabled(if: RustWorkspace.enabled))
struct RustConversationTests {
    @Test func projectChoiceAloneNeverGrantsAccess() async throws {
        try await RustWorkspace.withWorkspace { fixture in
            let api = fixture.api
            let grant = try await api.currentClient()
            try #require(grant.clientID == fixture.session.clientID && grant.clientID != "owner")
            try #require(grant.projectID == fixture.projectID && grant.accountID == fixture.accountID)
            try #require(grant.scopes == ["read", "run", "approve"])
            // A project grant cannot be reused for an unrelated account or a
            // conversation outside the project, even with file access off.
            try await expectFailure(
                api.prepareThreadStart(
                    accountID: UUID().uuidString.lowercased(), prompt: "wrong account",
                    projectID: fixture.projectID),
                status: 403, code: "forbidden")
            try await expectFailure(
                api.prepareThreadStart(accountID: fixture.accountID, prompt: "outside this project"),
                status: 403, code: "forbidden")

            let receipt = try await api.prepareThreadStart(
                accountID: fixture.accountID, prompt: "hello", projectID: fixture.projectID
            ).send()
            let page = try await fixture.waitFor(receipt, status: .completed)
            #expect(page.thread.access == "none" && page.thread.path == nil)
            #expect(page.turns.map(\.access) == ["none"] && page.pending.isEmpty)
            let review = try await api.changesDiff(threadID: receipt.threadID, turnID: receipt.turnID)
            #expect(!review.available && review.files.isEmpty && review.preexisting.isEmpty)
            try await expectFailure(
                api.prepareTurnStart(
                    threadID: receipt.threadID, prompt: "change access", access: .edit,
                    expectedHeadTurnID: receipt.turnID),
                status: 403, code: "forbidden")

            let read = try await api.prepareThreadStart(
                accountID: fixture.accountID, prompt: "read", projectID: fixture.projectID, access: .read
            ).send()
            let visible = try await fixture.waitFor(read, status: .completed)
            #expect(visible.thread.access == "read" && visible.turns.map(\.access) == ["read"])
            let path = try #require(visible.thread.path)
            #expect(URL(fileURLWithPath: path).resolvingSymlinksInPath().path == fixture.projectURL.path)
            let rows = try await api.listThreads(projectID: fixture.projectID)
            #expect(Set(rows.map(\.threadID)) == [receipt.threadID, read.threadID])
            #expect(rows.allSatisfy { $0.accountID == fixture.accountID })
            #expect(rows.first { $0.threadID == receipt.threadID }?.path == nil)
        }
    }

    @Test func accessDowngradeSurvivesRetriesAndStaleWindows() async throws {
        try await RustWorkspace.withWorkspace { fixture in
            let api = fixture.api
            let first = try await api.prepareThreadStart(
                accountID: fixture.accountID, prompt: "first", projectID: fixture.projectID, access: .edit
            ).send()
            _ = try await fixture.waitFor(first, status: .completed)
            let edit = try api.prepareTurnStart(
                threadID: first.threadID, prompt: "second", access: .edit, expectedHeadTurnID: first.turnID)
            let second = try await edit.send()
            _ = try await fixture.waitFor(second, status: .completed)

            // Another window prepared this before the user withdrew project access.
            let other = try MisoAPI(loopback: fixture.session.endpoint.url, token: fixture.session.token)
            let stale = try other.prepareTurnStart(
                threadID: first.threadID, prompt: "ask", access: .edit, expectedHeadTurnID: second.turnID)
            let withdrawalID = UUID().uuidString
            let third = try await fixture.withdrawProjectAccess(after: second, requestID: withdrawalID)
            _ = try await fixture.waitFor(third, status: .completed)
            try await expectFailure(stale, status: 409, code: "stale_turn")

            // Recovering an earlier lost reply must not execute that turn again.
            #expect(try await edit.send() == second)
            #expect(try await fixture.withdrawProjectAccess(after: second, requestID: withdrawalID) == third)
            try await expectFailure(
                other.prepareTurnStart(
                    requestID: edit.requestID, threadID: first.threadID, prompt: "second", access: .none,
                    expectedHeadTurnID: first.turnID),
                status: 409, code: "request_conflict")
            let page = try await fixture.waitFor(third, status: .completed)
            #expect(page.thread.access == "none" && page.thread.path == nil)
            #expect(page.turns.map(\.access) == ["edit", "edit", "none"])
            #expect(page.turns.map(\.turnID) == [first.turnID, second.turnID, third.turnID])
            #expect(page.pending.isEmpty)
        }
    }

    @Test func eventReconnectReplaysTheMissedTurn() async throws {
        try await RustWorkspace.withWorkspace { fixture in
            try await withThrowingTaskGroup(of: Void.self) { group in
                group.addTask {
                    let (first, cursor) = try await Self.startWhileSubscribed(fixture)
                    // The first stream is gone. Make a complete change before subscribing again.
                    let api = fixture.api
                    try await api.prepareTurnCancel(threadID: first.threadID, turnID: first.turnID).send()
                    _ = try await fixture.waitFor(first, status: .cancelled)

                    var stream = try await api.events(after: cursor).makeAsyncIterator()
                    try await Self.wait(for: first, status: "cancelled", on: &stream)
                    let next = try await api.prepareTurnStart(
                        threadID: first.threadID, prompt: "again", access: .none, expectedHeadTurnID: first.turnID
                    ).send()
                    try await Self.wait(for: next, status: "running", on: &stream)
                    let done = try await fixture.waitFor(next, status: .completed)
                    #expect(done.turns.map(\.status) == ["cancelled", "completed"])
                    #expect(done.turns.map(\.access) == ["none", "none"])
                    #expect(done.thread.path == nil && done.thread.access == "none")
                }
                group.addTask {
                    try await Task.sleep(for: .seconds(25))
                    throw EventTimeout()
                }
                defer { group.cancelAll() }
                _ = try await group.next()
            }
        }
    }

    private struct EventTimeout: Error {}

    @discardableResult private static func wait(
        for receipt: MisoAPI.Receipt, status: String, on stream: inout MisoAPI.Changes.AsyncIterator
    ) async throws -> String {
        while let group = try await stream.next() {
            guard case .saved(let cursor, let changes) = group else { break }
            for case .thread(let row) in changes
            where row.threadID == receipt.threadID
                && row.turnID == receipt.turnID && row.status == status
            {
                return cursor
            }
        }
        throw EventTimeout()
    }

    private static func startWhileSubscribed(_ fixture: RustWorkspace) async throws -> (MisoAPI.Receipt, String) {
        let snapshot = try await fixture.api.readWorkspace()
        var stream = try await fixture.api.events(after: snapshot.cursor).makeAsyncIterator()
        let first = try await fixture.api.prepareThreadStart(
            accountID: fixture.accountID, prompt: "wait", projectID: fixture.projectID
        ).send()
        let cursor = try await wait(for: first, status: "running", on: &stream)
        _ = try await fixture.waitFor(first, status: .running)
        return (first, cursor)
    }

    @Test @MainActor func cleanupSurvivesCancellationDuringAnActiveTurn() async throws {
        var root: URL?
        let run = Task {
            try await RustWorkspace.withWorkspace { fixture in
                root = fixture.profileURL.deletingLastPathComponent()
                let active = try await fixture.api.prepareThreadStart(
                    accountID: fixture.accountID, prompt: "ask", projectID: fixture.projectID, access: .edit
                ).send()
                _ = try await fixture.waitFor(active, status: .waiting)
                withUnsafeCurrentTask { $0?.cancel() }
                try Task.checkCancellation()
            }
        }
        await #expect(throws: CancellationError.self) { try await run.value }
        let directory = try #require(root)
        #expect(!FileManager.default.fileExists(atPath: directory.path))
    }

    @Test func scopedTurnsApprovalsAndSavedReview() async throws {
        try await RustWorkspace.withWorkspace { fixture in
            let api = fixture.api
            let grant = try await api.currentClient()
            try #require(grant.clientID == fixture.session.clientID && grant.clientID != "owner")
            try #require(grant.projectID == fixture.projectID && grant.accountID == fixture.accountID)
            try #require(grant.scopes == ["read", "run", "approve"])

            let local = try await respond(in: fixture, location: .local, decision: .allowOnce)
            let review = try await api.changesDiff(threadID: local.threadID, turnID: local.turnID)
            #expect(review.ownerID == fixture.session.endpoint.deviceID)
            #expect(review.available && !review.omitted && review.preexisting.isEmpty)
            try #require(review.files.count == 1)
            let file = review.files[0]
            #expect(file.path == "notes.txt" && file.status == "modified" && !file.truncated)
            #expect(file.patch.contains("-original") && file.patch.contains("+during turn"))

            // A later checkout edit and later turns cannot replace the saved review.
            try Data("later\n".utf8).write(to: fixture.projectURL.appending(path: "notes.txt"))
            try await followUpAndCancel(in: fixture, first: local)
            #expect(try await api.changesDiff(threadID: local.threadID, turnID: local.turnID) == review)

            let tree = try await respond(in: fixture, location: .newWorktree(base: "HEAD"), decision: .deny)
            #expect(tree.threadID != local.threadID)
            let rows = try await api.listThreads(projectID: fixture.projectID)
            #expect(Set(rows.map(\.threadID)) == [local.threadID, tree.threadID])
            #expect(rows.count == 2)
        }
    }

    private func respond(
        in fixture: RustWorkspace, location: MisoAPI.ThreadLocation, decision: MisoAPI.ApprovalDecision
    ) async throws -> MisoAPI.Receipt {
        let api = fixture.api
        let request = try api.prepareThreadStart(
            accountID: fixture.accountID, prompt: "ask", projectID: fixture.projectID,
            location: location, access: .edit)
        let receipt = try await request.send()
        #expect(try await request.send() == receipt)
        let page = try await fixture.waitFor(receipt, status: .waiting)
        try #require(page.turns.count == 1 && page.pending.count == 1)
        try #require(page.thread.access == "edit" && page.turns[0].access == "edit")
        let approval = page.pending[0]
        try #require(approval.threadID == receipt.threadID && approval.turnID == receipt.turnID)
        let action = try JSONDecoder().decode([String: String].self, from: Data(approval.actionJSON.utf8))
        try #require(approval.agent == "fake" && approval.scope == "once")
        try #require(Set(approval.choices) == ["allowOnce", "deny"])
        try #require(action == ["kind": "demo", "description": "Record a simulated tool result"])
        try #require(approval.cwd == page.thread.path)
        // Rust and Foundation can spell the same macOS temporary directory
        // using different aliases. Compare resolved directory identities.
        let folder = URL(fileURLWithPath: approval.cwd).resolvingSymlinksInPath()

        switch location {
        case .local:
            try #require(page.thread.location.kind == "local" && folder.path == fixture.projectURL.path)
            // The fake agent only requests permission. Give the real Git review
            // a known change after the server captured its turn-start baseline.
            try Data("during turn\n".utf8).write(to: fixture.projectURL.appending(path: "notes.txt"))
            let reader = try await fixture.service.session(projectID: fixture.projectID, scopes: ["read"])
            let readOnly = try MisoAPI(loopback: reader.endpoint.url, token: reader.token)
            try await expectFailure(
                readOnly.prepareApprovalResponse(
                    threadID: receipt.threadID, turnID: receipt.turnID, approvalID: approval.approvalID,
                    decision: .deny), status: 403, code: "forbidden")
        case .newWorktree(let base):
            #expect(page.thread.location.kind == "newWorktree" && page.thread.location.base == base)
            #expect(page.thread.baseCommit == fixture.seedCommit)
            let root = fixture.profileURL.appending(path: "worktrees")
            let checkout = root.appending(component: receipt.threadID).resolvingSymlinksInPath()
            try #require(checkout.deletingLastPathComponent().path == root.path)
            try #require(folder.path == checkout.path)
            #expect(try String(contentsOf: checkout.appending(path: "notes.txt"), encoding: .utf8) == "original\n")
        }

        let answer = try api.prepareApprovalResponse(
            threadID: receipt.threadID, turnID: receipt.turnID, approvalID: approval.approvalID, decision: decision
        )
        // A second client reconnects under the same grant, sees the same
        // pending action, but loses the race to answer it.
        let observer = try MisoAPI(loopback: fixture.session.endpoint.url, token: fixture.session.token)
        let reconnected = try await observer.readTranscript(id: receipt.threadID)
        try #require(reconnected.pending == [approval])
        let opposite = try observer.prepareApprovalResponse(
            threadID: receipt.threadID, turnID: receipt.turnID, approvalID: approval.approvalID,
            decision: decision == .allowOnce ? .deny : .allowOnce)
        try await answer.send()
        try await answer.send()
        try await expectFailure(opposite, status: 409, code: "stale_approval")
        let done = try await fixture.waitFor(receipt, status: .completed)
        #expect(done.pending.isEmpty && done.turns.count == 1)
        let allowed = decision == .allowOnce
        let expected: [MisoAPI.Entry.Kind] = [
            .message(role: "user", text: "ask", phase: nil, attachments: []),
            .tool(
                state: allowed ? "completed" : "declined", call: .other, output: allowed ? "approved" : "denied"),
            .message(role: "assistant", text: "Done.", phase: nil, attachments: []),
        ]
        #expect(done.entries.map(\.kind) == expected)
        return receipt
    }

    private func followUpAndCancel(in fixture: RustWorkspace, first: MisoAPI.Receipt) async throws {
        let api = fixture.api
        let request = try api.prepareTurnStart(
            threadID: first.threadID, prompt: "wait", access: .edit, expectedHeadTurnID: first.turnID)
        let receipt = try await request.send()
        #expect(receipt.turnID != first.turnID && receipt.threadID == first.threadID)
        #expect(try await request.send() == receipt)
        let active = try await fixture.waitFor(receipt, status: .running) { page in
            page.entries.contains { $0.turnID == receipt.turnID && $0.replyText == "waiting" }
        }
        #expect(active.turns.map(\.turnID) == [first.turnID, receipt.turnID])
        await #expect(throws: ServiceFailure.busy) {
            try await fixture.service.stop(instanceID: fixture.instanceID)
        }
        try await expectFailure(
            api.prepareTurnCancel(threadID: first.threadID, turnID: first.turnID), status: 409, code: "stale_turn")
        let stop = try api.prepareTurnCancel(threadID: receipt.threadID, turnID: receipt.turnID)
        try await stop.send()
        let cancelled = try await fixture.waitFor(receipt, status: .cancelled)
        #expect(cancelled.turns.map(\.status) == ["completed", "cancelled"])
        try await stop.send()

        let after = try await api.prepareTurnStart(
            threadID: first.threadID, prompt: "continue", access: .edit, expectedHeadTurnID: receipt.turnID
        ).send()
        let done = try await fixture.waitFor(after, status: .completed)
        #expect(done.turns.map(\.turnID) == [first.turnID, receipt.turnID, after.turnID])
        #expect(done.entries.compactMap(\.userText) == ["ask", "wait", "continue"])
        #expect(done.entries.last?.replyText == "continue")
    }

    private func expectFailure<Output: Sendable>(
        _ request: MisoAPI.PreparedMutation<Output>, status: Int, code: String
    ) async throws {
        do {
            _ = try await request.send()
            Issue.record("Expected the Rust server to reject the mutation")
        } catch MisoAPI.Failure.server(let received, let reason, _) {
            #expect(received == status && reason == code)
        }
    }
}
