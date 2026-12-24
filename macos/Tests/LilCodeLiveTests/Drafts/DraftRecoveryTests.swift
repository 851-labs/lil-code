import CryptoKit
import Foundation
import LilCodeClient
import Testing

@testable import LilCodeLive

struct DraftRecoveryTests {
    @Test func projectlessConversationsKeepTheirTextButCannotRestoreProjectOperations() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        let scope = DraftScope(deviceID: "server", clientID: "grant", accountID: "account")
        let reply = SavedDraft(text: "Reply", requestID: "retry", expectedHeadTurnID: "turn")
        let saved = SavedWindow(selected: "t", fresh: SavedDraft(text: "Hello"), threads: ["t": reply])
        #expect(saved.fresh.access == .none && reply.access == .none)
        try await store.save(saved, for: scope)
        for invalid in [
            SavedDraft(text: "Read", access: .read),
            SavedDraft(text: "Edit", access: .edit, requestID: "pending"),
            SavedDraft(text: "Worktree", location: .newWorktree),
        ] {
            await #expect(throws: DraftStore.Failure.invalidInput) {
                try await store.save(SavedWindow(fresh: invalid), for: scope)
            }
            await #expect(throws: DraftStore.Failure.invalidInput) {
                try await store.save([SavedWindow(threads: ["t": invalid])], for: scope)
            }
        }
        try await store.flush()
        #expect(try await fixture.store.load(scope) == [saved])
        #expect(try await fixture.store.load(fixture.scope).isEmpty)
    }

    @Test func permissionsBelongOnlyToTheWindowAndDraftBeingRecovered() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        let active = SavedDraft(text: "Inspect", access: .read)
        let retry = SavedDraft(text: "Run", access: .edit, requestID: "retry", expectedHeadTurnID: "turn")
        let blank = SavedDraft(text: " \n", location: .newWorktree, access: .edit, baseBranch: "feature")
        let first = SavedWindow(
            selected: "same", fresh: blank, threads: ["same": retry, "empty": blank, "other": active])
        let second = SavedWindow(selected: "same", threads: ["same": SavedDraft(text: "Another reply")])
        try await store.save([first, second], for: fixture.scope)
        try await store.flush()
        let restored = try await fixture.store.load(fixture.scope)
        var expected = first
        expected.fresh = SavedDraft(text: blank.text)
        expected.threads["empty"] = SavedDraft(text: blank.text)
        #expect(restored == [expected, second])
        #expect(first.forRecovery == expected)
        #expect(first.fresh == blank)

        var edited = second
        edited.fresh = SavedDraft(access: .read)
        edited.threads["same"] = blank
        try await store.save(edited, for: fixture.scope)
        try await store.flush()
        let next = try await fixture.store.load(fixture.scope)
        #expect(next.first == expected)
        #expect(next.last?.fresh == SavedDraft())
        #expect(next.last?.threads["same"] == SavedDraft(text: blank.text))
    }

    @Test func unchangedInputAloneKeepsThePendingRequestAndOriginalHead() {
        let pending = SavedDraft(
            text: "café", location: .newWorktree, access: .edit, baseBranch: "é",
            requestID: "request", expectedHeadTurnID: "first")
        var same = SavedDraft(text: "café", location: .newWorktree, access: .edit, baseBranch: "é")
        same.preserveRequestID(from: pending)
        #expect(same == pending)
        for change in [
            SavedDraft(text: "cafe\u{301}", location: .newWorktree, access: .edit, baseBranch: "é"),
            SavedDraft(text: "café", location: .newWorktree, access: .edit, baseBranch: "e\u{301}"),
            SavedDraft(text: "café", location: .local, access: .edit, baseBranch: "é"),
            SavedDraft(text: "café", location: .newWorktree, access: .read, baseBranch: "é"),
            SavedDraft(text: "café", location: .newWorktree, access: .none, baseBranch: "é"),
        ] {
            var changed = change
            changed.preserveRequestID(from: pending)
            #expect(changed.requestID == nil && changed.expectedHeadTurnID == nil)
        }
        same.preserveRequestID(from: nil)
        #expect(same.requestID == nil && same.expectedHeadTurnID == nil)
    }

    @Test func aReceiptCannotClearAnotherHeadOrChangedAccess() {
        let pending = SavedDraft(text: "Reply", access: .read, requestID: "ré", expectedHeadTurnID: "é")
        var window = SavedWindow(threads: ["t": pending])
        var changed = pending
        changed.expectedHeadTurnID = "e\u{301}"
        let differentHead = window.acknowledge(changed, threadID: "t")
        changed = pending
        changed.requestID = "re\u{301}"
        let differentRequest = window.acknowledge(changed, threadID: "t")
        changed = pending
        changed.access = .edit
        let differentAccess = window.acknowledge(changed, threadID: "t")
        #expect(!differentHead && !differentRequest && !differentAccess)
        #expect(window.threads["t"] == pending)
        let exact = window.acknowledge(pending, threadID: "t")
        #expect(exact && window.threads["t"] == SavedDraft())
    }

    @Test func onlyPendingFollowUpsMayCarryAHeadAndTheyRequireOne() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        let followUp = SavedDraft(text: "Reply", requestID: "request", expectedHeadTurnID: "turn")
        for invalid in [
            SavedWindow(fresh: followUp),
            SavedWindow(threads: ["t": SavedDraft(text: "Reply", expectedHeadTurnID: "turn")]),
            SavedWindow(threads: ["t": SavedDraft(text: "Reply", requestID: "request")]),
            SavedWindow(threads: ["t": SavedDraft(text: "Reply", requestID: "request", expectedHeadTurnID: " ")]),
        ] {
            await #expect(throws: DraftStore.Failure.invalidInput) {
                try await store.save(invalid, for: fixture.scope)
            }
        }
        var cleared = followUp
        cleared.requestID = nil
        #expect(cleared.expectedHeadTurnID == nil)
        #expect(try await store.load(fixture.scope).isEmpty)
    }

    @Test func previousArchivesStayUntouchedAndCannotSupplyPermissions() async throws {
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let store = fixture.store
        #expect(try await store.load(fixture.scope).isEmpty)
        let priorHash = SHA256.hash(data: Data(fixture.scope.identity.utf8))
        let priorName = priorHash.map { String(format: "%02x", $0) }.joined() + ".drafts"
        let prior = fixture.directory.appending(path: priorName)
        let bytes = Data("incompatible archive".utf8)
        try bytes.write(to: prior)
        try fixture.mode(0o600, prior)
        #expect(try await store.load(fixture.scope).isEmpty)
        let fresh = SavedWindow()
        try await store.save(fresh, for: fixture.scope)
        try await store.flush()
        #expect(try await fixture.store.load(fixture.scope) == [fresh])
        #expect(try Data(contentsOf: prior) == bytes)
    }
}
