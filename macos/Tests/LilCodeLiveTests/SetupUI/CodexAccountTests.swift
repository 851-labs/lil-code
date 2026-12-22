import AppKit
import Testing

@testable import LilCodeLive

@MainActor struct CodexAccountTests {
    @Test func secureFieldAndPasteUseTheStandardResponderChain() throws {
        _ = NSApplication.shared
        let app = LiveApplication()
        let menus = app.setupMenus()
        let edit = try #require(menus.items.compactMap(\.submenu).first { $0.title == "Edit" })
        let paste = try #require(edit.items.first { $0.action == #selector(NSText.paste(_:)) })
        #expect(paste.keyEquivalent == "v" && paste.keyEquivalentModifierMask == .command && paste.target == nil)
        var calls = 0
        let sheet = KeyAccountSheet(provider: .codex, name: "Codex API 1") { bytes in
            calls += 1
            #expect(bytes == nil)
        }
        defer { sheet.cancel() }
        #expect(!sheet.window.isRestorable && sheet.window.title.contains("API"))
        try #require(sheet.window.makeFirstResponder(sheet.key))
        let editor = try #require(sheet.key.currentEditor() as? NSTextView)
        #expect(editor.responds(to: paste.action))
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        try #require(board.setString("inert-test-value", forType: .string))
        try #require(editor.readSelection(from: board, type: .string))
        #expect(sheet.key.stringValue == "inert-test-value")
        #expect(!sheet.save.isEnabled)
        sheet.sharing.performClick(nil)
        #expect(!sheet.save.isEnabled)
        sheet.billing.performClick(nil)
        #expect(sheet.save.isEnabled)
        sheet.billing.performClick(nil)
        #expect(!sheet.save.isEnabled)
        #expect(calls == 0)
        sheet.dismiss.performClick(nil)
        #expect(calls == 1 && sheet.key.stringValue.isEmpty && !sheet.save.isEnabled)
        sheet.cancel()
        #expect(calls == 1)
    }

    @Test func savingAnAPIKeyRequiresBothChoicesAndDoesNotSelectItForBilling() throws {
        _ = NSApplication.shared
        let codex = URL(filePath: "/Example/native/codex")
        let panel = LocalSetupPanel(
            detected: [.codex: codex], onLoadAccounts: { _ in Issue.record("Unexpected load") },
            onConnect: { _ in Issue.record("Unexpected connection") })
        defer { panel.close() }
        var saves = 0
        panel.onAddAccount = { [weak panel] launch in
            #expect(launch.codex == codex && launch.providerNetwork)
            panel?.setBusy("Waiting for confirmation…")
            panel?.askForKey(name: "Codex API 1") { [weak panel] data in
                #expect(data == Data("inert-test-value".utf8))
                saves += 1
                panel?.showAccounts([.init(id: "fixture", name: "Codex API 1")])
            }
        }
        panel.welcome.more.performClick(nil)
        let form = panel.form
        form.send(.apiBilling)
        form.addAccount.performClick(nil)
        let sheet = try #require(panel.accountSheet)
        sheet.key.stringValue = "inert-test-value"
        sheet.billing.performClick(nil)
        #expect(!sheet.save.isEnabled && !form.connect.isEnabled)
        sheet.sharing.performClick(nil)
        sheet.save.performClick(nil)
        #expect(saves == 1 && panel.accountSheet == nil && sheet.key.stringValue.isEmpty)
        #expect(form.accounts.indexOfSelectedItem == 0 && form.accounts.numberOfItems == 2)
        #expect(form.allow.state == .off && !form.connect.isEnabled)
        sheet.cancel()
        #expect(saves == 1)
    }

    @Test func invalidKeyOrClosingParentCannotCreateAnAccount() throws {
        _ = NSApplication.shared
        let panel = LocalSetupPanel(detected: [:], onLoadAccounts: { _ in }, onConnect: { _ in })
        defer { panel.close() }
        var calls = 0
        panel.askForKey(name: "Codex API 1") { _ in calls += 1 }
        let sheet = try #require(panel.accountSheet)
        sheet.key.stringValue = "two words"
        sheet.billing.performClick(nil)
        sheet.sharing.performClick(nil)
        sheet.save.performClick(nil)
        #expect(calls == 0)
        panel.close()
        #expect(calls == 0 && sheet.key.stringValue.isEmpty && panel.accountSheet == nil)
    }
}

struct CodexAccountCommandTests {
    private typealias Script = ServiceScript
    private let launch = ServiceLaunch(codex: URL(filePath: "/usr/bin/true"), providerNetwork: true)
    private let hello =
        #"{"deviceId":"\#(Script.device)","version":1,"capabilities":["conversationAccess"]}"#
    private let list =
        #"{"accounts":[{"accountId":"a","name":"Codex API 1","agent":"codex","provider":"openai","auth":"apiKey","credentialStatus":"apiKey"}]}"#
    private let result =
        #"{"accountId":"b","name":"Codex API 2","agent":"codex","provider":"openai","auth":"apiKey","credentialStatus":"apiKey"}"#

    @Test func createIsAnExplicitSinglePurposePrivateCommand() async throws {
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)), .success(hello), .success(list),
            .success(Script.ready), .success(result),
        ])
        let service = script.service(launch: launch)
        let destination = try await service.prepareKeyAccount(for: .codex)
        #expect(destination.name == "Codex API 2")
        #expect(await script.calls.count == 4)
        for value in ["", "\n", "test value", String(repeating: "x", count: 4097)] {
            await #expect(throws: ServiceFailure.invalidRequest) {
                try await service.addKeyAccount(destination, key: Data(value.utf8))
            }
        }
        let key = "inert-test-value"
        let account = try await service.addKeyAccount(destination, key: Data(key.utf8))
        #expect(account.id == "b" && account.name == destination.name)
        let calls = await script.calls
        try #require(calls.count == 6)
        #expect(calls[2].args.suffix(3) == ["call", "server.hello", "-"])
        #expect(calls[3].args.suffix(3) == ["call", "account.list", "-"])
        let command = calls[5]
        #expect(command.args.suffix(3) == ["call", "account.save", "-"])
        #expect(!command.unlock && command.args[4] == Script.id)
        #expect(!calls.contains { $0.args.joined().contains(key) })
        let body = try JSONDecoder().decode([String: String].self, from: command.body)
        #expect(Set(body.keys) == ["credential", "agent", "auth", "name", "requestId"])
        #expect(body["credential"] == key && body["agent"] == "codex" && body["auth"] == "apiKey")
    }

    @Test func replacementAfterConsentCannotReceiveTheKey() async throws {
        let changed = Script.ready.replacingOccurrences(of: Script.id, with: UUID().uuidString.lowercased())
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)), .success(hello), .success(list),
            .success(changed),
        ])
        let service = script.service(launch: launch)
        let destination = try await service.prepareKeyAccount(for: .codex)
        await #expect(throws: ServiceFailure.changed) {
            try await service.addKeyAccount(destination, key: Data("inert-test-value".utf8))
        }
        #expect(await script.calls.map { $0.args[0] } == ["discover", "ensure", "api", "api", "discover"])
    }
}
