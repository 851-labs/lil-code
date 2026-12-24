import AppKit
import DependenciesTestSupport
import LilCodeSDK
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct ConversationClientTests {
    private enum Probe: Error { case missingReceipt, unexpectedOperation }

    @Test func swappingClientsAfterALostReceiptReconcilesOneRealTurn() async throws {
        _ = NSApplication.shared
        try await RustWorkspace.withWorkspace { fixture in
            let access = try await fixture.access()
            let store = fixture.draftStore
            let window = LiveWindow(access: access, feed: access.feed(), store: store, saved: .init())
            defer {
                window.disconnect()
                window.surface.window.close()
            }
            try await eventually("Ready to submit") { window.display.canSend }
            let content = try #require(window.surface.window.contentView as? Content)
            let editor = content.composer.editor
            let feature = content.model.conversations
            let live = try #require(feature.client)
            var accepted: String?
            var attempts = 0
            let interrupted = ConversationClient(refresh: live.refresh) { request in
                let operation = try live.prepare(request)
                guard case .submit(let draft) = request.action, case .deferred(let send) = operation.work
                else { throw Probe.unexpectedOperation }
                attempts += 1
                return ConversationOperation {
                    let saved = try await store.load(access.scope)
                    #expect(saved.first?.fresh == draft && draft.requestID != nil)
                    accepted = try await send().threadID
                    // Drop the response only after the disposable server accepted it.
                    throw Probe.missingReceipt
                }
            }
            feature.bind(interrupted, drafts: window.drafts)
            editor.insertText("First message 🪶", replacementRange: .init(location: 0, length: 0))
            content.composer.send()
            content.composer.send()
            await window.finishRequest()
            let id = try #require(accepted)
            try await eventually("An ambiguous result offers a retry") { window.display.recovery == .retry }
            #expect(window.drafts.value.selected == nil && window.drafts.value.fresh.requestID != nil)
            #expect(window.surface.input == "First message 🪶")
            content.composer.send()
            #expect(attempts == 1)
            feature.bind(live, drafts: window.drafts)
            let retry = try #require(
                content.composer.controls.subviews.compactMap { $0 as? NSButton }.first {
                    $0.title == window.display.notice && !$0.isHidden && $0.isEnabled
                })
            #expect(retry.sendAction(retry.action, to: retry.target))
            await window.finishRequest()
            try await eventually("Retry should open the existing conversation") {
                window.display.selected == id && window.display.canSend && !window.busy
            }
            let page = try await fixture.api.readTranscript(id: id)
            #expect(page.turns.count == 1)
            #expect(page.items.filter { $0.role == "user" }.map(\.text) == ["First message 🪶"])
            #expect(window.snapshot.threads.map(\.threadID) == [id])
            #expect(content.composer.editor === editor && window.surface.input.isEmpty)
            let restored = try await store.load(access.scope)
            #expect(restored.first?.fresh == SavedDraft() && restored.first?.selected == id)
        }
    }

    @Test func aCompetingServerTurnRequiresFreshConsentWithoutLosingTheReply() async throws {
        _ = NSApplication.shared
        try await RustWorkspace.withWorkspace { fixture in
            let access = try await fixture.access()
            let store = fixture.draftStore
            let first = try await fixture.api.prepareThreadStart(
                accountID: fixture.accountID, prompt: "initial", projectID: fixture.projectID, access: .edit
            ).send()
            _ = try await fixture.waitFor(first, status: .completed)
            let id = first.threadID
            let window = LiveWindow(access: access, feed: access.feed(), store: store, saved: .init(selected: id))
            defer {
                window.disconnect()
                window.surface.window.close()
            }
            try await eventually("Ready to reply") { window.display.canSend }
            let content = try #require(window.surface.window.contentView as? Content)
            let feature = content.model.conversations
            let live = try #require(feature.client)
            var competing: LilCodeAPI.Receipt?
            let racing = ConversationClient(refresh: live.refresh) { request in
                let operation = try live.prepare(request)
                guard case .submit(let draft) = request.action, case .deferred(let send) = operation.work
                else { throw Probe.unexpectedOperation }
                #expect(
                    request.threadID == id && draft.expectedHeadTurnID == first.turnID && draft.access == .edit)
                return ConversationOperation {
                    let second = try await fixture.withdrawProjectAccess(
                        after: first, requestID: UUID().uuidString)
                    _ = try await fixture.waitFor(second, status: .completed)
                    competing = second
                    return try await send()
                }
            }
            feature.bind(racing, drafts: window.drafts)
            content.model.perform(.access(.ask))
            content.model.draft.text = "My unsent reply"
            content.model.perform(.send)
            try #require(window.busy && window.drafts.input(id)?.requestID != nil)
            await window.finishRequest()
            let second = try #require(competing)
            try await eventually("Observe the newer head") {
                window.snapshot.transcripts[id]?.thread.turnID == second.turnID && window.display.canSend
            }
            #expect(window.display.recovery == .refresh)
            #expect(content.model.draft.text == "My unsent reply" && content.model.draft.access == .none)
            let restored = try await store.load(access.scope)
            let saved = try #require(restored.first?.threads[id])
            #expect(saved.requestID == nil && saved.expectedHeadTurnID == nil && saved.access == .none)
            #expect(saved.text == "My unsent reply")
            content.model.perform(.retryPending)
            #expect(!window.busy)
            let page = try await fixture.api.readTranscript(id: id)
            #expect(page.turns.count == 2)
            #expect(page.items.filter { $0.role == "user" }.map(\.text) == ["initial", "continue without files"])
        }
    }
}
