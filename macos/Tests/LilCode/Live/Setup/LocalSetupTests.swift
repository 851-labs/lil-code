import Foundation
import LilCodeClient
import Testing

@testable import LilCodeLive

struct LocalSetupTests {
    @Test func finderDiscoveryAcceptsNativeToolsWithoutLoadingAShell() throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let search = ProviderSearch(home: fixture.home, root: fixture.root, path: ":.:relative")
        #expect(search.detect().isEmpty)
        let codex = try fixture.install("Applications/Codex.app/Contents/Resources/codex")
        let claude = try fixture.install("home/.local/bin/claude")
        let detected = search.detect()
        #expect(detected == [.codex: codex, .claude: claude])
        for (provider, file) in detected {
            let selection = LocalSelection(
                provider: provider, executable: file, detected: detected)
            #expect(selection.launch == ServiceLaunch(codex: codex, claude: claude, providerNetwork: true))
        }

        let brew = try fixture.install("opt/homebrew/bin/codex")
        #expect(search.detect()[.codex] == brew)
        try FileManager.default.setAttributes([.posixPermissions: 0o777], ofItemAtPath: brew.path)
        #expect(search.detect()[.codex] == codex)
        try FileManager.default.removeItem(at: claude)
        try "#!/bin/sh\nexit 1\n".write(to: claude, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: claude.path)
        #expect(search.detect()[.claude] == nil)
        let custom = try fixture.install("Custom directory/claude")
        let customSearch = ProviderSearch(
            home: fixture.home, root: fixture.root, path: custom.deletingLastPathComponent().path)
        #expect(customSearch.detect()[.claude] == custom)
        #expect(LocalProvider(rawValue: "fake") == nil)
    }

    @Test(arguments: LocalProvider.subscriptions)
    func firstRunAndReopenUseTheSameAccountWithoutAProject(_ provider: LocalProvider) async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection(provider)
        let first = SetupPeer(selection)
        let setup = fixture.setup
        #expect(try setup.saved() == nil)
        let workspace = try await setup.connect(selection, using: first)
        #expect(workspace.projectID == nil && workspace.projectURL == nil)
        #expect(workspace.accountID == "account-1")
        #expect(workspace.accountName == "\(provider.title) on this Mac")
        #expect(
            await first.calls == [
                "server.hello", "account.list", "account.save", "account.bind", "agent.inspect", "session",
            ])
        #expect(try setup.savedProjects().isEmpty)
        let contents = try String(contentsOf: setup.settingsURL, encoding: .utf8)
        #expect(!contents.contains("synthetic-private-value"))
        #expect(!contents.contains("discard-this-marker"))
        #expect(!String(reflecting: workspace).contains(fixture.root.path))
        let attributes = try FileManager.default.attributesOfItem(atPath: setup.settingsURL.path)
        #expect(attributes[.posixPermissions] as? Int == 0o600)

        let reopened = LocalSetup(settingsURL: setup.settingsURL)
        let saved = try #require(try reopened.saved())
        #expect(saved == selection)
        let next = SetupPeer(saved, credential: "localLogin", port: 23456)
        let restored = try await reopened.connect(saved, using: next, restoring: true)
        #expect(restored.projectID == nil && restored.accountID == workspace.accountID)
        #expect(await next.calls == ["server.hello", "account.list", "agent.inspect", "session"])
    }

    @Test(arguments: LocalProvider.subscriptions)
    func failedLoginCannotIssueAndRetryReusesTheAccount(_ provider: LocalProvider) async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection(provider)
        let setup = fixture.setup
        let initial = SetupPeer(selection, status: "reauthenticationRequired")
        await #expect(throws: LocalSetupError.signInRequired(provider)) {
            try await setup.connect(selection, using: initial)
        }
        #expect(await initial.calls.last == "agent.inspect")
        #expect(try setup.saved() == nil)
        let retry = SetupPeer(selection, credential: "localLogin")
        _ = try await setup.connect(selection, using: retry)
        #expect(await retry.calls == ["server.hello", "account.list", "agent.inspect", "session"])
    }

    @Test func restoringDoesNotRebindARevokedAccountOrChangeBilling() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        let setup = fixture.setup
        let initial = SetupPeer(selection, credential: "reauthenticationRequired")
        _ = try await setup.connect(selection, using: initial)
        #expect(await !initial.calls.contains("account.save"))

        let revoked = SetupPeer(selection, credential: "reauthenticationRequired")
        for peer in [
            revoked, SetupPeer(selection),
            SetupPeer(selection, credential: "localLogin", accountID: "other-local"),
            SetupPeer(selection, credential: "credentialConflict"),
            SetupPeer(selection, credential: "localLogin", auth: "apiKey"),
            SetupPeer(selection, credential: "reauthenticationRequired", auth: "apiKey"),
        ] {
            await #expect(throws: LocalSetupError.accountChanged) {
                try await setup.connect(selection, using: peer, restoring: true)
            }
            #expect(await peer.calls == ["server.hello", "account.list"])
        }

        // Only a deliberate fresh connection can restore the local binding.
        let repaired = try await setup.connect(selection, using: revoked)
        #expect(repaired.accountID == "account-1")
        #expect(await revoked.calls.suffix(3) == ["account.bind", "agent.inspect", "session"])
        let replaced = SetupPeer(selection, credential: "localLogin", device: "other")
        await #expect(throws: ServiceFailure.changed) {
            try await setup.connect(selection, using: replaced, restoring: true)
        }
        #expect(await replaced.calls.isEmpty)
    }

    @Test func errorsNeverFallBackOrSaveUnconfirmedSettings() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        let setup = fixture.setup
        let replaced = SetupPeer(selection, replaced: true)
        await #expect(throws: ServiceFailure.changed) {
            try await setup.connect(selection, using: replaced)
        }
        for (status, error) in [
            ("unknown", LocalSetupError.inspectionFailed(.codex)), ("invalidExecutable", .missingTool(.codex)),
            ("keyConfigured", .accountChanged), ("networkDisabled", .inspectionFailed(.codex)),
        ] {
            let peer = SetupPeer(selection, status: status, credential: "localLogin")
            await #expect(throws: error) {
                try await setup.connect(selection, using: peer)
            }
            #expect(await peer.calls.last == "agent.inspect")
        }
        let unverified = SetupPeer(selection, credential: "localLogin", ready: false)
        await #expect(throws: LocalSetupError.inspectionFailed(.codex)) {
            try await setup.connect(selection, using: unverified)
        }
        #expect(await unverified.calls.last == "agent.inspect")
        try FileManager.default.removeItem(at: selection.executable)
        let missing = SetupPeer(selection)
        await #expect(throws: LocalSetupError.missingTool(.codex)) {
            try await setup.connect(selection, using: missing)
        }
        #expect(await missing.calls.isEmpty)
        #expect(try setup.saved() == nil)
    }
}

extension LocalSetupTests {
    @Test func openCodeRequiresItsOwnExplicitKeyEvenWithASignedInCodexAccount() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let file = try fixture.install("opt/homebrew/bin/opencode")
        let search = ProviderSearch(home: fixture.home, root: fixture.root, path: "")
        let detected = search.detect()
        #expect(detected == [.opencode: file])
        let local = LocalSelection(provider: .opencode, executable: file)
        #expect(!local.isValid)
        #expect(throws: LocalSetupError.keyAccountUnavailable) { try ProviderSignIn.command(for: local) }
        let peer = SetupPeer(local)
        await #expect(throws: LocalSetupError.keyAccountUnavailable) {
            try await fixture.setup.connect(local, using: peer)
        }
        #expect(await peer.calls.isEmpty)
        let api = LocalSelection(provider: .opencode, executable: file, keyAccountID: "a2", model: "openai/test")
        let keyed = SetupPeer(api, status: "keyConfigured")
        #expect(try api.launch.arguments() == ["--opencode", file.path, "--provider-network"])
        #expect(
            try await fixture.setup.keyAccounts(for: .opencode, using: keyed) == [
                LocalKeyAccount(id: "a2", name: "OpenCode")
            ])
        let account = try await fixture.setup.connect(api, using: keyed)
        #expect(account.accountID == "a2" && !account.selection.isSubscription)
        #expect(try fixture.setup.saved() == api)
        let wrong = LocalSelection(
            provider: .opencode, executable: file, keyAccountID: "other", model: "openai/test")
        let unverified = SetupPeer(wrong, status: "keyConfigured")
        await #expect(throws: LocalSetupError.keyAccountUnavailable) {
            try await fixture.setup.connect(wrong, using: unverified)
        }
        #expect(await unverified.calls == ["server.hello", "account.list"])
    }

    @Test func explicitKeyBillingRequiresTheChosenExistingCodexAccount() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let local = try fixture.selection()
        let discovery = SetupPeer(local, credential: "localLogin")
        let choices = try await setup.keyAccounts(for: .codex, using: discovery)
        #expect(choices == [LocalKeyAccount(id: "other", name: "Work")])
        #expect(await discovery.calls == ["server.hello", "account.list"])
        #expect(try setup.saved() == nil)

        let choice = try #require(choices.first)
        let api = LocalSelection(provider: .codex, executable: local.executable, keyAccountID: choice.id)
        let peer = SetupPeer(api, status: "keyConfigured", credential: "localLogin")
        let workspace = try await setup.connect(api, using: peer)
        #expect(workspace.accountID == choice.id && workspace.accountName == choice.name)
        #expect(workspace.projectID == nil)
        #expect(await peer.calls == ["server.hello", "account.list", "agent.inspect", "session"])
        let saved = try #require(try setup.saved())
        #expect(saved.keyAccountID == choice.id && !saved.isSubscription)
        let next = SetupPeer(api, status: "keyConfigured")
        let reopened = try await setup.connect(saved, using: next, restoring: true)
        #expect(reopened.accountID == choice.id)
        #expect(await next.calls == ["server.hello", "account.list", "agent.inspect", "session"])

        for changed in [
            SetupPeer(api, status: "ready", credential: "localLogin"),
            SetupPeer(api, status: "keyConfigured", ready: true),
            SetupPeer(api, status: "keyConfigured", keyAuth: "subscription"),
            SetupPeer(api, status: "keyConfigured", keyStatus: "reauthenticationRequired"),
        ] {
            await #expect(throws: LocalSetupError.keyAccountUnavailable) {
                try await setup.connect(saved, using: changed, restoring: true)
            }
            #expect(await !changed.calls.contains("session"))
        }
        for key in ["", "a0", "a2", "account-1", "removed"] {
            let invalid = LocalSelection(provider: .codex, executable: local.executable, keyAccountID: key)
            let unavailable = SetupPeer(invalid, credential: "localLogin")
            await #expect(throws: LocalSetupError.keyAccountUnavailable) {
                try await setup.connect(invalid, using: unavailable)
            }
            #expect(await unavailable.calls == (key.isEmpty ? [] : ["server.hello", "account.list"]))
        }
        #expect(try setup.saved() == saved)
    }
}

extension LocalSetupTests {
    @Test func replacedExecutableOrRedirectedSettingsCannotRestoreTrust() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        let setup = fixture.setup
        let first = SetupPeer(selection)
        _ = try await setup.connect(selection, using: first)

        let manager = FileManager.default
        let saved = fixture.root.appending(path: "copy")
        try manager.moveItem(at: setup.settingsURL, to: saved)
        try manager.createSymbolicLink(at: setup.settingsURL, withDestinationURL: saved)
        #expect(throws: LocalSetupError.settingsUnavailable) { try setup.saved() }
        try manager.removeItem(at: setup.settingsURL)
        try manager.moveItem(at: saved, to: setup.settingsURL)
        try manager.setAttributes([.posixPermissions: 0o666], ofItemAtPath: setup.settingsURL.path)
        #expect(throws: LocalSetupError.settingsUnavailable) { try setup.saved() }
        try manager.setAttributes([.posixPermissions: 0o600], ofItemAtPath: setup.settingsURL.path)

        try manager.moveItem(at: selection.executable, to: fixture.root.appending(path: "old-cli"))
        _ = try fixture.install("bin/codex")
        let peer = SetupPeer(selection, credential: "localLogin", trusted: true)
        await #expect(throws: LocalSetupError.missingTool(.codex)) {
            try await setup.connect(selection, using: peer, restoring: true)
        }
        #expect(await peer.calls.isEmpty)
    }
}

extension LocalSetupTests {
    @Test func reconnectingACustomProfileKeepsItsIdentityAndName() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let selection = try fixture.selection()
        let first = SetupPeer(selection, credential: "localLogin", name: "Personal")
        let previous = try await setup.connect(selection, using: first)
        let revoked = SetupPeer(selection, credential: "reauthenticationRequired", name: "Renamed")
        await #expect(throws: LocalSetupError.accountChanged) {
            try await setup.connect(selection, using: revoked, restoring: true)
        }
        #expect(await revoked.calls == ["server.hello", "account.list"])
        let restored = try await setup.connect(selection, using: revoked)
        #expect(restored.accountName == "Renamed" && restored.accountID == previous.accountID)
        #expect(await !revoked.calls.contains("account.save"))
        #expect(try setup.savedAccounts().map(\.name) == ["Renamed"])
    }

    @Test func addingASecondToolPreservesLaunchOptionsForEverySavedAccount() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let first = try fixture.selection(.codex)
        _ = try await setup.connect(first, using: SetupPeer(first))
        let second = LocalSelection(
            provider: .claude, executable: try fixture.install("bin/claude"), detected: [.codex: first.executable])
        _ = try await setup.connect(second, using: SetupPeer(second, accountID: "second"))
        let saved = try setup.savedAccounts()
        #expect(saved.map(\.selection.launch) == [second.launch, second.launch])
        let original = try #require(saved.first { $0.id == "account-1" })
        let peer = SetupPeer(original.selection, credential: "localLogin")
        let reopened = try await setup.connect(original.selection, using: peer, restoring: true)
        #expect(reopened.accountID == original.id)
        #expect(reopened.selection.executable == first.executable)
        #expect(await peer.calls == ["server.hello", "account.list", "agent.inspect", "session"])
    }

    @Test func aDamagedKeySelectionCannotBecomeASubscription() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let key = LocalSelection(
            provider: .codex, executable: try fixture.install("bin/codex"), keyAccountID: "other")
        _ = try await setup.connect(key, using: SetupPeer(key, status: "keyConfigured"))
        let original = try Data(contentsOf: setup.settingsURL)
        for field in ["auth", "keyAccountID"] {
            var settings = try #require(JSONSerialization.jsonObject(with: original) as? [String: Any])
            var accounts = try #require(settings["accounts"] as? [[String: Any]])
            var account = try #require(accounts[0]["value"] as? [String: Any])
            var selection = try #require(account["selection"] as? [String: Any])
            selection[field] = nil
            account["selection"] = selection
            accounts[0]["value"] = account
            settings["accounts"] = accounts
            try JSONSerialization.data(withJSONObject: settings).write(to: setup.settingsURL)
            #expect(throws: LocalSetupError.settingsUnavailable) { try setup.saved() }
        }
    }
}
