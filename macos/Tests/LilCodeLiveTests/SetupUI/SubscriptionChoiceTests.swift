import Foundation
import Testing

@testable import LilCodeLive

struct SubscriptionChoiceTests {
    let project = URL(filePath: "/Example/Repository")
    let tools: [LocalProvider: URL] = [
        .codex: URL(filePath: "/Example/bin/codex"), .claude: URL(filePath: "/Example/bin/claude"),
    ]

    @Test(arguments: LocalProvider.allCases)
    func projectCodingRequiresANewChoiceAndNeverBillsAnAPIAccount(_ provider: LocalProvider) throws {
        var setup = LocalSetupState(detected: tools, selection: nil)
        _ = setup.apply(.project(project))
        _ = setup.apply(.trust(true))
        _ = setup.apply(.allow(true))
        _ = setup.apply(.mode(.coding))
        _ = setup.apply(.provider(provider))
        #expect(!setup.usesAPI && !setup.trustsProject && !setup.allowsProvider)
        #expect(setup.apply(.loadAccounts) == nil && setup.apply(.addAccount) == nil)
        _ = setup.apply(.trust(true))
        _ = setup.apply(.allow(true))
        #expect(setup.canConnect)
        _ = setup.apply(.apiBilling)
        #expect(setup.usesAPI && !setup.canConnect && !setup.canAllow)
        _ = setup.apply(.loadAccounts)
        _ = setup.apply(.accounts([LocalKeyAccount(id: "paid", name: "Team")]))
        _ = setup.apply(.account("paid"))
        _ = setup.apply(.trust(true))
        _ = setup.apply(.allow(true))
        #expect(setup.canConnect)
        _ = setup.apply(.provider(provider))
        #expect(!setup.usesAPI && !setup.canConnect && setup.accountID == nil && setup.accounts.isEmpty)
        _ = setup.apply(.trust(true))
        _ = setup.apply(.allow(true))
        _ = setup.apply(.project(project.appending(path: "Another")))
        #expect(!setup.trustsProject && !setup.allowsProvider)
        _ = setup.apply(.trust(true))
        #expect(setup.apply(.connect) == nil)
        _ = setup.apply(.allow(true))
        guard case .connect(let selected) = setup.apply(.connect) else {
            Issue.record("Expected a confirmed subscription selection")
            return
        }
        #expect(selected.provider == provider && selected.keyAccountID == nil)
        #expect(selected.mode == .subscriptionProject && selected.executable == tools[provider])
        let restored = try JSONDecoder().decode(LocalSelection.self, from: JSONEncoder().encode(selected))
        #expect(restored == selected)
        let panel = LocalSetupState(detected: [:], selection: restored)
        #expect(panel.mode == .coding && panel.provider == provider && !panel.canConnect && !panel.usesAPI)
    }

    @Test func oldLoginsRestoreOnlyAsChatAndBillingMismatchIsRejected() throws {
        for key: String? in [nil, "key"] {
            let saved = LocalSelection(
                provider: .codex, executable: try #require(tools[.codex]), project: project, keyAccountID: key)
            var json = try #require(
                JSONSerialization.jsonObject(with: JSONEncoder().encode(saved)) as? [String: Any])
            json.removeValue(forKey: "mode")
            func decode() throws -> LocalSelection {
                try JSONDecoder().decode(LocalSelection.self, from: JSONSerialization.data(withJSONObject: json))
            }
            #expect(try decode() == saved)
            json["mode"] = key == nil ? "apiProject" : "subscriptionProject"
            #expect(throws: (any Error).self) { try decode() }
            json["mode"] = "unknown-mode"
            #expect(throws: (any Error).self) { try decode() }
        }
    }
}
