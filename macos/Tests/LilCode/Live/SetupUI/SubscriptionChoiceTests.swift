import Foundation
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

struct SubscriptionChoiceTests {
    let tools: [LocalProvider: URL] = [
        .codex: URL(filePath: "/Example/bin/codex"), .claude: URL(filePath: "/Example/bin/claude"),
    ]

    @Test(arguments: LocalProvider.subscriptions)
    func choosingASubscriptionNeverUsesAnAPIAccount(_ provider: LocalProvider) throws {
        let saved = LocalSelection(
            provider: .codex, executable: try #require(tools[.codex]), detected: tools, keyAccountID: "paid")
        var state = AccountSetupState(detected: tools, selection: saved.accountChoice)
        #expect(state.apply(.connect) == nil)
        #expect(state.apply(.provider(provider)) == nil)
        guard case .connect(let selected) = state.apply(.connect) else {
            Issue.record("Choosing an installed provider should connect immediately")
            return
        }
        #expect(selected.isSubscription && selected.keyAccountID == nil)
        #expect(selected.provider == provider && selected.executable == tools[provider])
        #expect(selected.tools == saved.launch.tools)
        let restored = try JSONDecoder().decode(
            LocalSelection.self, from: JSONEncoder().encode(LocalSelection(selected)))
        #expect(restored.accountChoice == selected)
        #expect(state.apply(.connect) == nil)
    }

    @Test func accountChoicesPreserveOnlyTheSelectedBillingAndAllTools() throws {
        let tool = URL(filePath: "/Example/custom/codex")
        let choice = AccountChoice(
            provider: .codex, executable: tool, detected: tools, keyAccountID: "sample-account")
        let saved = LocalSelection(choice)
        #expect(!saved.isSubscription && saved.isValid)
        #expect(saved.launch[.codex] == tool && saved.launch[.claude] == tools[.claude])
        #expect(saved.launch.providerNetwork)
        #expect(saved.accountChoice == choice)
        #expect(!String(reflecting: choice).contains("sample-account"))
        #expect(!String(describing: choice).contains("custom"))
        let openCode = AccountChoice(
            provider: .opencode, executable: URL(filePath: "/Example/bin/opencode"), detected: tools,
            keyAccountID: "sample-account", model: "openai/test-1")
        #expect(LocalSelection(openCode).accountChoice == openCode)
    }

    @Test func switchingBillingOrGoingBackClearsTheSelectedAPIAccount() {
        var state = AccountSetupState(detected: tools, selection: nil)

        _ = state.apply(.apiBilling)
        for action: AccountSetupState.Action in [.provider(.claude), .back] {
            _ = state.apply(.loadAccounts)
            _ = state.apply(.accounts([.init(id: "paid", name: "Team")]))
            _ = state.apply(.account("paid"))
            _ = state.apply(.allow(true))
            #expect(state.canConnect)
            _ = state.apply(action)
            #expect(!state.usesAPI && !state.allowsAPI && state.accountID == nil && state.accounts.isEmpty)
            #expect(state.apply(.loadAccounts) == nil && state.apply(.addAccount) == nil)

            _ = state.apply(.apiBilling)
            _ = state.apply(.allow(true))
            #expect(!state.canConnect && state.apply(.connect) == nil)
        }
    }

    @Test func failedDetectionDoesNotConnectOrAcceptLateResults() {
        var state = AccountSetupState(detected: [:], selection: nil)
        #expect(state.apply(.provider(.claude)) == nil)
        #expect(state.provider == .claude && !state.canConnect)
        _ = state.apply(.checkAgain)
        _ = state.apply(.found(.codex, tools[.codex]))
        #expect(state.progress != nil && state.executable == nil)
        _ = state.apply(.found(.claude, nil))
        #expect(state.progress == nil && state.error != nil && !state.canConnect)
        _ = state.apply(.found(.claude, tools[.claude]))
        #expect(state.executable == nil && state.apply(.connect) == nil)
    }

    @Test func aChangedCredentialCannotSilentlyChangeBilling() throws {
        for key: String? in [nil, "key"] {
            let saved = LocalSelection(
                provider: .codex, executable: try #require(tools[.codex]), keyAccountID: key)
            var json = try #require(
                JSONSerialization.jsonObject(with: JSONEncoder().encode(saved)) as? [String: Any])
            func decode() throws -> LocalSelection {
                try JSONDecoder().decode(LocalSelection.self, from: JSONSerialization.data(withJSONObject: json))
            }
            #expect(try decode() == saved)
            json["auth"] = key == nil ? "apiKey" : "subscription"
            #expect(try !decode().isValid)
            #expect(try decode().accountChoice == nil)
            json.removeValue(forKey: "auth")
            #expect(throws: (any Error).self) { try decode() }
        }
    }
}
