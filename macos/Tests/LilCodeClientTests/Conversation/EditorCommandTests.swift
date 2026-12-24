import DependenciesTestSupport
import Foundation
import LilCodeFixtures
import Testing

@testable import LilCodeClient

@MainActor @Suite(.dependency(\.continuousClock, .immediate))
struct EditorCommandTests {
    @Test func sampleAccountTransferKeepsDisplacedInputWithinItsProject() throws {
        let example = ExampleWorkspace(project: ExampleWorkspace.fieldbook, sampleHistory: true)
        let model = example.model
        let connection = try #require(model.connection)
        let thread = try #require(model.selected)
        model.perform(.newThread)
        model.perform(.chooseProject(ExampleWorkspace.fieldbook.id))
        model.perform(.access(.readOnly))
        model.draft.text = "Already here"
        model.perform(.select(thread))
        model.perform(.account(ExampleWorkspace.claude.id))
        #expect(model.draft.text.isEmpty)
        model.perform(.access(.ask))
        model.draft.text = "Moved explicitly"
        model.perform(.account(ExampleWorkspace.codex.id))
        #expect(model.draft.text == "Moved explicitly" && model.draft.access == .ask)
        #expect(connection.state.recovery == .reopenDraft)

        model.perform(.chooseProject("home"))
        #expect(
            model.draft.text == "Moved explicitly" && model.draft.access == .none
                && connection.state.recovery == nil)
        connection.send(.reopenDraft)
        #expect(model.draft.text == "Moved explicitly" && model.draft.access == .none)
        model.perform(.chooseProject(ExampleWorkspace.fieldbook.id))
        connection.send(.recover(.reopenDraft))
        #expect(model.draft.text == "Already here" && model.draft.access == .readOnly)
        connection.send(.reopenDraft)
        #expect(model.draft.text == "Moved explicitly" && model.draft.access == .none)
    }

    @Test func leavingAnEmptyEditorClearsAccessButPreservesTheThreadCheckout() throws {
        let example = ExampleWorkspace(project: ExampleWorkspace.fieldbook, sampleHistory: true)
        for model in [example.model, ConversationModel(client: MockClient())] {
            let thread = try #require(model.threads.first { $0.project == model.project })
            model.perform(.newThread)
            model.perform(.chooseProject(model.connection != nil ? ExampleWorkspace.fieldbook.id : thread.project))
            model.perform(.access(.ask))
            model.perform(.location(.worktree))
            model.draft.text = " \n"
            model.perform(.select(thread.id))
            model.perform(.newThread)
            model.perform(.chooseProject(model.connection != nil ? ExampleWorkspace.fieldbook.id : thread.project))
            #expect(model.draft.text == " \n")
            #expect(model.draft.access == .none && model.draft.location == .local)
        }
        let window = SavedWindow(threads: ["t": SavedDraft(text: "", access: .edit)]).forRecovery
        let input = window.reply(to: "t", worktree: true, base: "release")
        #expect(input.worktree && input.base == "release" && input.access == .none)
    }

    @Test(.dependency(\.uuid, .incrementing))
    func simulatedAndConnectedEditorsMakeTheSameDecisions() async throws {
        let client = ControlledClient()
        let local = ConversationModel(client: client)
        let example = ExampleWorkspace(project: ExampleWorkspace.fieldbook)
        let connected = example.model
        for model in [local, connected] {
            model.draft.text = " \n\t "
            model.perform(.send)
            #expect(model.selected == nil)
            model.perform(.access(.ask))
            model.perform(.location(.worktree))
            model.perform(.branch("release"))
            model.perform(.branch("missing"))
            #expect(model.draft.branch == "release")
            model.draft.text = "Check this change 🇯🇵"
            model.perform(.send)
            #expect(model.draft.text.isEmpty && model.draft.access == .none)
            #expect(model.draft.location == .worktree && model.draft.branch == "release")
            model.perform(.access(.none))
            model.perform(.location(.local))
            #expect(model.draft.location == .worktree)
        }
        let request = Approval(action: "Run swift test", folder: "Sample")
        try #require(client.calls.count == 1)
        #expect(client.calls[0].input.access == .ask)
        client.streams[0].yield(.request(request))
        try await eventually { local.current?.phase == .waiting(request) }
        for model in [local, connected] {
            let id = try #require(model.selected)
            guard case .waiting(let shown) = model.current?.phase else {
                Issue.record("Expected the scripted approval")
                return
            }
            model.draft.text = "Private follow-up"
            model.perform(.access(.readOnly))
            model.perform(.send)
            var stale = shown
            stale.id = UUID()
            model.perform(.respond(id, stale, true))
            #expect(model.current?.phase == .waiting(shown))
            model.perform(.respond(id, shown, false))
            model.perform(.respond(id, shown, true))
            #expect(model.current?.phase != .waiting(shown))
            #expect(model.draft.text == "Private follow-up" && model.draft.access == .readOnly)
        }
        try #require(client.calls.count == 2)
        #expect(client.calls[1].decision?.1 == false && client.calls[1].input.text.isEmpty)
        client.streams[1].finish()
        try await eventually { local.current?.phase == .idle }
    }

    @Test(arguments: [true, false])
    func connectedEffectsStayBoundToTheDisplayedScopeAndServerIDs(newGrant: Bool) throws {
        var state = ConnectedState(
            project: "Project", provider: "Codex", accountID: "account", accountName: "Account",
            projectID: "project")
        state.threads = [.init(id: "server-thread", title: "Thread", model: "Model")]
        state.selected = "server-thread"
        state.threads[0].status = .approval(
            id: "approval", summary: "Run tests", folder: "Folder", details: "swift test")
        state.canDecide = true
        let connection = WindowConnection(state)
        let model = ConversationModel(connection: connection)
        var received: [ConversationRequest] = []
        let client = ConversationClient { request in
            received.append(request)
            return ConversationOperation(immediate: { ConversationReceipt(threadID: "server-thread") })
        }
        model.conversations.bind(client, drafts: WindowDrafts(.init(selected: "server-thread"), writer: .memory))
        connection.send = { _ in Issue.record("Unexpected navigation") }
        let first = try #require(model.selected)
        guard case .waiting(let original) = model.current?.phase else {
            Issue.record("Missing approval")
            return
        }
        if newGrant { state.authorizationID = UUID() } else { state.projectBinding = "replacement" }
        model.apply(state)
        let second = try #require(model.selected)
        #expect(first != second)
        model.perform(.select(first))
        model.perform(.respond(first, original, true))
        model.perform(.respond(second, original, true))
        model.perform(.stop)
        #expect(received.isEmpty)

        guard case .waiting(let current) = model.current?.phase else {
            Issue.record("Missing replacement approval")
            return
        }
        model.perform(.respond(second, current, false))
        try #require(received.count == 1)
        guard received.first?.threadID == "server-thread",
            case .decide("approval", "swift test", false) = received.first?.action
        else {
            Issue.record("The effect must refer to the server thread and exact displayed approval")
            return
        }
        state.locked = true
        state.canSend = true
        state.canStop = true
        model.apply(state)
        model.perform(.respond(second, current, true))
        model.perform(.stop)
        model.perform(.new("Project"))
        model.draft.text = "Cannot cross the lock"
        #expect(received.count == 1 && model.draft.text.isEmpty)
    }
}
