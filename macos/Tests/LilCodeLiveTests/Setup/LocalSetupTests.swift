import Foundation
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
                provider: provider, executable: file, project: fixture.project, detected: detected)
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

    @Test(arguments: LocalProvider.allCases)
    func firstRunAndReopenUseServerIDsAndTheSameLocalBinding(_ provider: LocalProvider) async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection(provider)
        let first = SetupPeer(selection)
        let setup = fixture.setup
        #expect(try setup.saved() == nil)
        let workspace = try await setup.connect(selection, using: first, trustingProject: true)
        #expect(workspace.projectID == "project-1")
        #expect(workspace.accountID == "account-1")
        #expect(
            await first.calls == [
                "project.list", "account.list", "account.save", "account.bind",
                "agent.inspect", "project.register", "session",
            ])
        let contents = try String(contentsOf: setup.settingsURL, encoding: .utf8)
        #expect(!contents.contains("synthetic-private-value"))
        #expect(!contents.contains("discard-this-marker"))
        #expect(!String(reflecting: workspace).contains(fixture.root.path))
        let attributes = try FileManager.default.attributesOfItem(atPath: setup.settingsURL.path)
        #expect(attributes[.posixPermissions] as? Int == 0o600)

        let reopened = LocalSetup(settingsURL: setup.settingsURL)
        let saved = try #require(try reopened.saved())
        #expect(saved == selection)
        let next = SetupPeer(saved, credential: "localLogin", trusted: true)
        let restored = try await reopened.connect(saved, using: next, trustingProject: false)
        #expect(restored.projectID == workspace.projectID)
        #expect(restored.accountID == workspace.accountID)
        #expect(await next.calls == ["project.list", "account.list", "agent.inspect", "session"])
    }

    @Test(arguments: LocalProvider.allCases)
    func failedLoginCannotTrustOrIssueAndRetryReusesTheAccount(_ provider: LocalProvider) async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection(provider)
        let setup = fixture.setup
        let initial = SetupPeer(selection, status: "reauthenticationRequired")
        await #expect(throws: LocalSetupError.signInRequired(provider)) {
            try await setup.connect(selection, using: initial, trustingProject: true)
        }
        #expect(await initial.calls.last == "agent.inspect")
        #expect(try setup.saved() == nil)
        let retry = SetupPeer(selection, credential: "localLogin", trusted: false)
        _ = try await setup.connect(selection, using: retry, trustingProject: true)
        #expect(await retry.calls == ["project.list", "account.list", "agent.inspect", "project.bind", "session"])
    }

    @Test func reopeningCannotGrantTrustOrBindAnotherAccount() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        let setup = fixture.setup
        let initial = SetupPeer(selection, credential: "reauthenticationRequired")
        _ = try await setup.connect(selection, using: initial, trustingProject: true)
        #expect(await !initial.calls.contains("account.save"))

        for peer in [
            SetupPeer(selection, credential: "localLogin", trusted: false),
            SetupPeer(selection, credential: "localLogin", trusted: true, device: "other"),
            SetupPeer(selection, credential: "localLogin", trusted: true, projectID: "other"),
        ] {
            await #expect(throws: LocalSetupError.trustRequired) {
                try await setup.connect(selection, using: peer, trustingProject: false)
            }
            #expect(await !peer.calls.contains("account.list"))
        }
        for peer in [
            SetupPeer(selection, credential: "reauthenticationRequired", trusted: true),
            SetupPeer(selection, credential: "localLogin", trusted: true, accountID: "other-local"),
            SetupPeer(selection, credential: "credentialConflict", trusted: true),
        ] {
            await #expect(throws: LocalSetupError.accountChanged) {
                try await setup.connect(selection, using: peer, trustingProject: false)
            }
            #expect(await peer.calls == ["project.list", "account.list"])
        }

        try FileManager.default.moveItem(at: fixture.project, to: fixture.root.appending(path: "old"))
        try FileManager.default.createDirectory(at: fixture.project, withIntermediateDirectories: false)
        let changed = SetupPeer(selection, credential: "localLogin", trusted: true)
        await #expect(throws: LocalSetupError.trustRequired) {
            try await setup.connect(selection, using: changed, trustingProject: false)
        }
        #expect(await changed.calls.isEmpty)
    }

    @Test func errorsNeverFallBackOrSaveUnconfirmedSettings() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        let setup = fixture.setup
        let replaced = SetupPeer(selection, replaced: true)
        await #expect(throws: ServiceFailure.changed) {
            try await setup.connect(selection, using: replaced, trustingProject: true)
        }
        for (status, error) in [
            ("unknown", LocalSetupError.inspectionFailed(.codex)), ("invalidExecutable", .missingTool(.codex)),
            ("keyConfigured", .accountChanged), ("networkDisabled", .inspectionFailed(.codex)),
        ] {
            let peer = SetupPeer(selection, status: status, credential: "localLogin")
            await #expect(throws: error) {
                try await setup.connect(selection, using: peer, trustingProject: true)
            }
            #expect(await peer.calls.last == "agent.inspect")
        }
        try FileManager.default.removeItem(at: selection.executable)
        let missing = SetupPeer(selection)
        await #expect(throws: LocalSetupError.missingTool(.codex)) {
            try await setup.connect(selection, using: missing, trustingProject: true)
        }
        #expect(await missing.calls.isEmpty)
        #expect(try setup.saved() == nil)
    }
}

extension LocalSetupTests {
    @Test func projectCodingRequiresTheChosenExistingCodexAccount() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let local = try fixture.selection()
        let discovery = SetupPeer(local, credential: "localLogin")
        let choices = try await setup.keyAccounts(using: discovery)
        #expect(choices == [LocalKeyAccount(id: "other", name: "Work")])
        #expect(await discovery.calls == ["account.list"])
        #expect(try setup.saved() == nil)

        let choice = try #require(choices.first)
        let coding = LocalSelection(
            provider: .codex, executable: local.executable, project: local.project, keyAccountID: choice.id)
        let peer = SetupPeer(coding, status: "keyConfigured", credential: "localLogin")
        let workspace = try await setup.connect(coding, using: peer, trustingProject: true)
        #expect(workspace.accountID == choice.id)
        #expect(
            await peer.calls == ["project.list", "account.list", "agent.inspect", "project.register", "session"])
        let saved = try #require(try setup.saved())
        #expect(saved.keyAccountID == choice.id)
        let next = SetupPeer(coding, status: "keyConfigured", trusted: true)
        let reopened = try await setup.connect(saved, using: next, trustingProject: false)
        #expect(reopened.accountID == choice.id)
        #expect(await next.calls == ["project.list", "account.list", "agent.inspect", "session"])

        // A native login is ready for chat, never a substitute for coding.
        let changed = SetupPeer(coding, status: "ready", credential: "localLogin", trusted: true)
        await #expect(throws: LocalSetupError.keyAccountUnavailable) {
            try await setup.connect(saved, using: changed, trustingProject: false)
        }
        #expect(await changed.calls.last == "agent.inspect")
        for key in ["", "a0", "a2", "account-1", "removed"] {
            let invalid = LocalSelection(
                provider: .codex, executable: local.executable, project: local.project, keyAccountID: key)
            let unavailable = SetupPeer(invalid, credential: "localLogin")
            await #expect(throws: LocalSetupError.keyAccountUnavailable) {
                try await setup.connect(invalid, using: unavailable, trustingProject: true)
            }
            #expect(await unavailable.calls == (key.isEmpty ? [] : ["project.list", "account.list"]))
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
        _ = try await setup.connect(selection, using: first, trustingProject: true)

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
            try await setup.connect(selection, using: peer, trustingProject: false)
        }
        #expect(await peer.calls.isEmpty)
    }
}
