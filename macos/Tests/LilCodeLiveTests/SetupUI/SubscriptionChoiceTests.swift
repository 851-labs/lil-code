import Foundation
import Testing

@testable import LilCodeLive

struct SubscriptionChoiceTests {
    let tools: [LocalProvider: URL] = [
        .codex: URL(filePath: "/Example/bin/codex"), .claude: URL(filePath: "/Example/bin/claude"),
    ]

    @Test(arguments: LocalProvider.subscriptions)
    func choosingASubscriptionNeverUsesAnAPIAccount(_ provider: LocalProvider) throws {
        let saved = LocalSelection(
            provider: .codex, executable: try #require(tools[.codex]), detected: tools, keyAccountID: "paid")
        var state = LocalSetupState(detected: tools, selection: saved)
        #expect(state.apply(.loadAccounts) == nil && state.apply(.addAccount) == nil)
        #expect(state.apply(.connect) == nil)
        guard case .connect(let selected) = state.apply(.subscription(provider)) else {
            Issue.record("Choosing an installed provider should connect immediately")
            return
        }
        #expect(selected.isSubscription && selected.keyAccountID == nil)
        #expect(selected.provider == provider && selected.executable == tools[provider])
        #expect(selected.launch == saved.launch)
        let restored = try JSONDecoder().decode(LocalSelection.self, from: JSONEncoder().encode(selected))
        #expect(restored == selected)
        #expect(state.apply(.subscription(provider)) == nil)
        #expect(state.apply(.connect) == nil)
    }

    @Test func switchingBillingOrGoingBackClearsTheSelectedAPIAccount() {
        var state = LocalSetupState(detected: tools, selection: nil)
        _ = state.apply(.options())
        _ = state.apply(.apiBilling)
        for action: LocalSetupState.Action in [.provider(.claude), .back] {
            _ = state.apply(.loadAccounts)
            _ = state.apply(.accounts([.init(id: "paid", name: "Team")]))
            _ = state.apply(.account("paid"))
            _ = state.apply(.allow(true))
            #expect(state.canConnect)
            _ = state.apply(action)
            #expect(!state.usesAPI && !state.allowsAPI && state.accountID == nil && state.accounts.isEmpty)
            #expect(state.apply(.loadAccounts) == nil && state.apply(.addAccount) == nil)
            _ = state.apply(.options())
            _ = state.apply(.apiBilling)
            _ = state.apply(.allow(true))
            #expect(!state.canConnect && state.apply(.connect) == nil)
        }
    }

    @Test func failedDetectionDoesNotConnectOrAcceptLateResults() {
        var state = LocalSetupState(detected: [:], selection: nil)
        #expect(state.apply(.subscription(.claude)) == nil)
        #expect(state.showsOptions && !state.canConnect)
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
            json.removeValue(forKey: "auth")
            #expect(throws: (any Error).self) { try decode() }
        }
    }
}
