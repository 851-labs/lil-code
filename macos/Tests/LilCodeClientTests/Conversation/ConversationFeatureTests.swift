import DependenciesTestSupport
import Foundation
import LilCodeFixtures
import Testing

@testable import LilCodeClient

@MainActor
@Suite(.dependency(\.uuid, .incrementing), .dependency(\.continuousClock, ContinuousClock()))
struct ConversationFeatureTests {
    private enum Failure: Error { case unavailable }

    private func state(_ text: String = "Draft") -> ConnectedState {
        var state = ConnectedState(
            project: "Example", provider: "Test", accountID: "account", accountName: "Work", projectID: "project")
        state.fresh = .init(text: text)
        state.canSend = true
        return state
    }

    @Test func swappingThePixelbookClientRetainsTheDraftAndItsValidationRules() throws {
        let sample = ExampleWorkspace(project: ExampleWorkspace.fieldbook)
        let model = sample.model
        let feature = model.conversations
        let original = try #require(feature.client)
        model.perform(.access(.ask))
        model.draft.text = "Review"
        let before = sample.drafts.value
        var inputs: [SavedDraft] = []
        let invalid = ConversationClient { request in
            guard case .submit(let draft) = request.action else { throw Failure.unavailable }
            inputs.append(draft)
            throw ConversationFailure.invalid
        }
        feature.replaceClient(invalid)
        model.perform(.send)
        #expect(inputs.count == 1 && inputs.first?.text == "Review" && inputs.first?.access == .edit)
        #expect(sample.drafts.value == before && before.fresh.requestID == nil)
        #expect(model.selected == nil && !feature.busy)

        feature.replaceClient(original)
        model.perform(.send)
        let id = try #require(model.selected)
        guard case .waiting(let approval) = model.current?.phase else { throw Failure.unavailable }
        model.draft.text = "Follow-up"
        model.perform(.respond(id, approval, false))
        #expect(model.current?.phase == .idle && model.draft.text == "Follow-up")
        #expect(model.current?.entries.map(\.block) == [.prompt("Review"), .status("Declined")])
    }

    @Test func clientsFromAnotherWorkspaceCannotConsumeAFreshDraft() throws {
        let other = ExampleWorkspace(account: ExampleWorkspace.claude)
        let client = try #require(other.model.conversations.client)
        let source = ControlledClient()
        for replacement in [client, .streaming(source)] {
            let sample = ExampleWorkspace(project: ExampleWorkspace.fieldbook)
            let feature = sample.model.conversations
            let original = try #require(feature.client)
            sample.model.draft.text = "Private to this account"
            let saved = sample.drafts.value
            feature.replaceClient(replacement)
            sample.model.perform(.send)
            #expect(sample.drafts.value == saved && sample.model.selected == nil)
            #expect(source.calls.isEmpty && other.model.threads.isEmpty)
            feature.replaceClient(original)
            sample.model.perform(.send)
            #expect(sample.model.current?.entries.first?.block == .prompt("Private to this account"))
        }
    }

    @Test func replacingAPrivateStreamPreservesPartialOutputAndRejectsLateEvents() async throws {
        let first = ControlledClient()
        let next = ControlledClient()
        let model = ConversationModel(client: first)
        model.draft.text = "Initial"
        model.perform(.send)
        let id = try #require(model.selected)
        let stream = try #require(first.streams.first)
        stream.yield(.delta("Partial"))
        try await eventually { model.current?.entries.last?.block == .reply("Partial") }
        model.draft.text = "Next draft"
        model.conversations.replaceClient(.streaming(next))
        #expect(model.canRetry)
        model.perform(.retry(id))
        let replacement = try #require(next.streams.first)
        stream.yield(.delta("Stale"))
        stream.finish()
        replacement.yield(.delta("Replacement"))
        replacement.finish()
        try await eventually { model.current?.phase == .idle }
        #expect(next.calls.map(\.input.text) == ["Initial"])
        #expect(model.draft.text == "Next draft")
        #expect(
            model.current?.entries.map(\.block) == [
                .prompt("Initial"), .reply("Partial"), .status("Retrying"), .reply("Replacement"),
            ])
    }

    @Test func confirmationIsSingleUseAndRequiresTheExactDisplayedRequest() async throws {
        var page = state()
        var row = ConnectedState.Row(id: "one", title: "Title", model: "Test")
        row.status = .approval(id: "request", summary: "Run tests", folder: "Example", details: "echo café")
        page.threads = [row]
        page.canDecide = true
        page.selected = row.id
        let model = ConversationModel(connection: WindowConnection(page))
        let feature = model.conversations
        var confirmation: (@MainActor (Bool) -> Void)?
        let ask: ConversationOperation.Confirm = { confirmation = $0 }
        var answers: [Bool] = []
        let client = ConversationClient { request in
            guard case .decide(_, _, let allow) = request.action else { throw Failure.unavailable }
            return ConversationOperation(confirm: ask) {
                answers.append(allow)
                return ConversationReceipt(threadID: "one")
            }
        }
        let drafts = WindowDrafts(.init(selected: row.id), writer: .memory)
        feature.bind(client, drafts: drafts)
        let id = try #require(model.selected)
        guard case .waiting(let original) = model.current?.phase else { throw Failure.unavailable }
        model.perform(.respond(id, original, true))
        let previous = try #require(confirmation)
        #expect(feature.reviewOpen && feature.busy)
        // Canonically equivalent Unicode can describe different command bytes.
        page.threads[0].status = .approval(
            id: "request", summary: "Run tests", folder: "Example", details: "echo cafe\u{301}")
        model.apply(page)
        previous(true)
        await feature.finishRequest()
        #expect(answers.isEmpty && !feature.busy)
        guard case .waiting(let current) = model.current?.phase else { throw Failure.unavailable }
        model.perform(.respond(id, original, true))
        #expect(!feature.reviewOpen)
        model.perform(.respond(id, current, true))
        let retired = try #require(confirmation)
        feature.replaceClient(client)
        retired(true)
        #expect(answers.isEmpty && !feature.busy)
        model.perform(.respond(id, current, false))
        let active = try #require(confirmation)
        previous(true)
        active(true)
        active(true)
        await feature.finishRequest()
        #expect(answers == [false] && !feature.busy)
    }

    @MainActor private final class Writer {
        var events: [String] = []
        var failed = true

        func save(_ value: SavedWindow) {
            events.append(value.fresh.requestID == nil ? "cleared" : "pending")
        }

        func flush() throws {
            events.append("flush")
            if failed { throw Failure.unavailable }
        }
    }

    @Test func aFailedDiskBarrierCannotSendAndSavingAgainCannotImplicitlyRetry() async throws {
        var page = state()
        page.initialModel = "Original"
        let writer = Writer()
        let drafts = WindowDrafts(
            .init(fresh: SavedDraft(page.fresh)),
            writer: .persistent(save: { await writer.save($0) }, flush: { try await writer.flush() }))
        let model = ConversationModel(connection: WindowConnection(page))
        let feature = model.conversations
        var attempts: [SavedDraft] = []
        let client = ConversationClient { request in
            guard case .submit(let draft) = request.action else { throw Failure.unavailable }
            attempts.append(draft)
            return ConversationOperation {
                writer.events.append("sent")
                return ConversationReceipt(threadID: "one")
            }
        }
        feature.bind(client, drafts: drafts)
        model.perform(.send)
        model.perform(.send)
        await feature.finishRequest()
        try #require(attempts.count == 1 && attempts[0].requestID != nil)
        #expect(drafts.problem && drafts.value.fresh == attempts[0])
        #expect(writer.events == ["pending", "flush"])
        writer.failed = false
        feature.retrySave()
        await feature.finishRequest()
        #expect(!drafts.problem && attempts.count == 1)
        #expect(writer.events == ["pending", "flush", "pending", "flush"])
        page.recovery = .retry
        page.canSend = false
        model.apply(page)
        model.perform(.retryPending)
        await feature.finishRequest()
        #expect(attempts == [attempts[0], attempts[0]])
        #expect(attempts[0].requestModel == "Original")
        #expect(writer.events.suffix(5) == ["pending", "flush", "sent", "cleared", "flush"])
        #expect(drafts.value.fresh == SavedDraft())
    }

    @Test func aLateReceiptFromARetiredClientCannotClearOrNavigateTheNewEditor() async throws {
        let page = state("Same text")
        let model = ConversationModel(connection: WindowConnection(page))
        let feature = model.conversations
        let old = WindowDrafts(.init(fresh: SavedDraft(page.fresh)), writer: .memory)
        let current = WindowDrafts(.init(fresh: SavedDraft(page.fresh)), writer: .memory)
        var resume: CheckedContinuation<Void, Never>?
        var returned = false
        var selections: [String] = []
        feature.selected = { selections.append($0) }
        let held = ConversationClient { _ in
            ConversationOperation {
                await withCheckedContinuation { resume = $0 }
                returned = true
                return ConversationReceipt(threadID: "retired")
            }
        }
        feature.bind(held, drafts: old)
        model.perform(.send)
        try await eventually { resume != nil }
        let replacement = ConversationClient { _ in
            ConversationOperation { ConversationReceipt(threadID: "new") }
        }
        feature.bind(replacement, drafts: current)
        resume?.resume()
        try await eventually { returned }
        #expect(selections.isEmpty && old.value.fresh.requestID != nil)
        #expect(current.value.fresh.text == "Same text" && current.value.fresh.requestID == nil)
        model.perform(.send)
        await feature.finishRequest()
        #expect(selections == ["new"] && current.value.fresh.text.isEmpty)
    }
}
