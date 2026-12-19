import Foundation
import LilCodeSDK
import Testing

@testable import LilCodeLive

/// Run with LIL_CODE_TEST_HELPER set to the absolute path of a local Rust lil-code executable.
@Suite(.enabled(if: RustWorkspace.enabled))
struct RustConversationTests {
    @Test func eventReconnectRefreshesTheMissedTurn() async throws {
        try await RustWorkspace.withWorkspace { fixture in
            try await withThrowingTaskGroup(of: Void.self) { group in
                group.addTask {
                    let first = try await Self.startWhileSubscribed(fixture)
                    // The first stream is gone. Make a complete change before subscribing again.
                    let api = fixture.api
                    try await api.prepareTurnCancel(threadID: first.threadID, turnID: first.turnID).send()
                    _ = try await fixture.waitFor(first, status: .cancelled)

                    var stream = try await api.events().makeAsyncIterator()
                    let ready = try await stream.next()
                    try #require(ready == .ready)
                    let snapshot = try await api.readTranscript(id: first.threadID)
                    #expect(snapshot.thread.turnID == first.turnID && snapshot.thread.knownStatus == .cancelled)

                    let next = try await api.prepareTurnStart(threadID: first.threadID, prompt: "again").send()
                    let hint = try await stream.next()
                    #expect(hint == .changed(projectID: fixture.projectID))
                    let done = try await fixture.waitFor(next, status: .completed)
                    #expect(done.turns.map(\.status) == ["cancelled", "completed"])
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

    private static func startWhileSubscribed(_ fixture: RustWorkspace) async throws -> LilCodeAPI.Receipt {
        var stream = try await fixture.api.events().makeAsyncIterator()
        let ready = try await stream.next()
        try #require(ready == .ready)
        let first = try await fixture.api.prepareThreadStart(
            projectID: fixture.projectID, prompt: "wait", agent: "fake"
        ).send()
        let hint = try await stream.next()
        try #require(hint == .changed(projectID: fixture.projectID))
        _ = try await fixture.waitFor(first, status: .running)
        return first
    }

    @Test @MainActor func cleanupSurvivesCancellationDuringAnActiveTurn() async throws {
        var root: URL?
        let run = Task {
            try await RustWorkspace.withWorkspace { fixture in
                root = fixture.profileURL.deletingLastPathComponent()
                let active = try await fixture.api.prepareThreadStart(
                    projectID: fixture.projectID, prompt: "ask", agent: "fake"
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
            try #require(grant.projectID == fixture.projectID && grant.accountID == nil)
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
        in fixture: RustWorkspace, location: LilCodeAPI.ThreadLocation, decision: LilCodeAPI.ApprovalDecision
    ) async throws -> LilCodeAPI.Receipt {
        let api = fixture.api
        let request = try api.prepareThreadStart(
            projectID: fixture.projectID, prompt: "ask", location: location, agent: "fake", access: .edit)
        let receipt = try await request.send()
        #expect(try await request.send() == receipt)
        let page = try await fixture.waitFor(receipt, status: .waiting)
        try #require(page.turns.count == 1 && page.pending.count == 1)
        let approval = page.pending[0]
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
            let readOnly = try LilCodeAPI(loopback: reader.endpoint.url, token: reader.token)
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
        let observer = try LilCodeAPI(loopback: fixture.session.endpoint.url, token: fixture.session.token)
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
        #expect(done.items.map(\.role) == ["user", "tool", "assistant"])
        #expect(done.items.map(\.text) == ["ask", decision == .allowOnce ? "approved" : "denied", "Done."])
        return receipt
    }

    private func followUpAndCancel(in fixture: RustWorkspace, first: LilCodeAPI.Receipt) async throws {
        let api = fixture.api
        let request = try api.prepareTurnStart(threadID: first.threadID, prompt: "wait")
        let receipt = try await request.send()
        #expect(receipt.turnID != first.turnID && receipt.threadID == first.threadID)
        #expect(try await request.send() == receipt)
        let active = try await fixture.waitFor(receipt, status: .running) { page in
            page.items.contains { $0.turnID == receipt.turnID && $0.role == "assistant" && $0.text == "waiting" }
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

        let after = try await api.prepareTurnStart(threadID: first.threadID, prompt: "continue").send()
        let done = try await fixture.waitFor(after, status: .completed)
        #expect(done.turns.map(\.turnID) == [first.turnID, receipt.turnID, after.turnID])
        #expect(done.items.filter { $0.role == "user" }.map(\.text) == ["ask", "wait", "continue"])
        #expect(done.items.last?.role == "assistant" && done.items.last?.text == "continue")
    }

    private func expectFailure(
        _ request: LilCodeAPI.PreparedMutation<Void>, status: Int, code: String
    ) async throws {
        do {
            try await request.send()
            Issue.record("Expected the Rust server to reject the mutation")
        } catch LilCodeAPI.Failure.server(let received, let reason, _) {
            #expect(received == status && reason == code)
        }
    }
}
