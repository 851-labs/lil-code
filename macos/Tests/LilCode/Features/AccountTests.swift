import DependenciesTestSupport
import Testing

@testable import LilCodeClient

@MainActor
@Suite(.dependency(\.continuousClock, ContinuousClock()), .dependency(\.uuid, .incrementing))
struct AccountTests {
    @Test func unavailableIdentityCannotSubmitOrFallBack() throws {
        let model = ConversationModel(client: MockClient())
        model.draft.text = "review"
        model.perform(.host(.mini))
        #expect(!model.available)
        model.perform(.send)
        #expect(model.selected == nil)
        #expect(model.draft.text == "review")
        #expect(model.account?.name == "Work")
        model.perform(.account("personal"))
        #expect(model.available)
        #expect(model.draft.identity.provider == "Claude")
        #expect(model.draft.identity.model == "Balanced")
        model.perform(.model("Fast"))
        #expect(model.draft.identity.model == "Balanced")
        model.perform(.model("Quick"))
        model.perform(.send)
        let item = try #require(model.current)
        model.perform(.stop)
        model.perform(.host(.mac))
        model.perform(.account("studio"))
        #expect(model.draft.identity == item.draft.identity)
        #expect(item.draft.identity.host == .mini)
        #expect(item.draft.identity.model == "Quick")
    }

    @Test func simulatedConnectionsStayOnOneHost() {
        let model = ConversationModel(client: MockClient())
        model.perform(.connection("work", .mac, false))
        model.perform(.connection("work", .mini, true))
        #expect(!model.available)
        #expect(model.account?.connected == [.mini])
        model.perform(.host(.mini))
        #expect(model.available)
        model.perform(.new(model.projects[1]))
        #expect(!model.available)
        #expect(ConversationModel(client: MockClient()).available)
    }
}
