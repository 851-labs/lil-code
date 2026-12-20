import Foundation
import Testing

@testable import LilCodeLive

struct ProjectAccessTests {
    @Test func rejectOlderHelpersBeforeAnyAccountOrProjectChanges() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        for capabilities in [[], ["sse", "approvals", "unknown"]] {
            let old = SetupPeer(selection, capabilities: capabilities)
            let endpoint = await old.ensure()
            await #expect(throws: LocalSetupError.conversationAccessUnsupported(endpoint)) {
                try await fixture.setup.connect(selection, using: old)
            }
            await #expect(throws: LocalSetupError.conversationAccessUnsupported(endpoint)) {
                try await fixture.setup.register(fixture.project, using: old)
            }
            #expect(await old.calls == ["server.hello", "server.hello"])
        }
        #expect(try fixture.setup.saved() == nil)
        #expect(try fixture.setup.savedProjects().isEmpty)
    }

    @Test func trustPromptRejectsAReplacementBeforeRegistration() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let peer = try SetupPeer(fixture.selection(), folder: fixture.project)
        let original = try FileIdentity.project(fixture.project)
        try FileManager.default.moveItem(at: fixture.project, to: fixture.root.appending(path: "before"))
        try FileManager.default.createDirectory(at: fixture.project, withIntermediateDirectories: false)
        await #expect(throws: LocalSetupError.trustRequired) {
            try await fixture.setup.register(fixture.project, using: peer, confirmed: original)
        }
        #expect(await peer.calls.isEmpty)
        #expect(try fixture.setup.savedProjects().isEmpty)
    }

    @Test func trustIsIndependentOfAccountsAndDoesNotSelectAProjectOnReopen() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let selection = try fixture.selection()
        let first = SetupPeer(selection, folder: fixture.project)
        let project = try await setup.register(fixture.project, using: first)
        #expect(project.id == "project-1")
        #expect(try project.url.path == FileIdentity.project(fixture.project).path)
        #expect(await first.calls == ["server.hello", "project.list", "project.register", "project.list"])
        #expect(try setup.savedProjects() == [project])
        #expect(try setup.savedAccounts().isEmpty)

        let accountOnly = try await setup.connect(selection, using: first)
        #expect(accountOnly.projectURL == nil && accountOnly.projectID == nil)
        let opened = try await setup.connect(selection, using: first, restoring: true, projectID: project.id)
        #expect(opened.projectURL == project.url && opened.projectID == project.id)
        #expect(await first.sessionProjects == [nil, project.id])
        #expect(!String(reflecting: opened).contains(project.url.path))
        let next = SetupPeer(selection, credential: "localLogin")
        let reopened = try await setup.connect(#require(try setup.saved()), using: next, restoring: true)
        #expect(reopened.accountID == opened.accountID && reopened.projectID == nil)
        #expect(await next.calls == ["server.hello", "account.list", "agent.inspect", "session"])
    }

    @Test func savedProjectsAreSharedAcrossNamedAccountsWithoutRebinding() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let codex = try fixture.selection(.codex)
        let claude = try fixture.selection(.claude)
        let api = LocalSelection(provider: .codex, executable: codex.executable, keyAccountID: "other")
        let first = SetupPeer(codex, credential: "localLogin", name: "Personal", folder: fixture.project)
        let project = try await setup.register(fixture.project, using: first)
        _ = try await setup.connect(codex, using: first, projectID: project.id)
        let second = SetupPeer(
            claude, credential: "localLogin", trusted: true, accountID: "account-2", name: "Studio",
            folder: fixture.project)
        let other = try await setup.connect(claude, using: second, projectID: project.id)
        #expect(other.accountID == "account-2" && other.projectID == project.id)
        let key = SetupPeer(api, status: "keyConfigured", trusted: true, folder: fixture.project)
        let third = try await setup.connect(api, using: key, projectID: project.id)
        #expect(!third.selection.isSubscription && third.projectID == project.id)

        let restarted = LocalSetup(settingsURL: setup.settingsURL)
        let accounts = try restarted.savedAccounts()
        #expect(accounts.map(\.name) == ["Work", "Studio", "Personal"])
        #expect(accounts.map(\.selection) == [api, claude, codex])
        #expect(try restarted.saved() == api)
        #expect(try restarted.savedProjects() == [project])
        let chosen = try #require(accounts.first { $0.id == "account-1" })
        let next = SetupPeer(
            codex, credential: "localLogin", trusted: true, name: "Personal", folder: fixture.project)
        _ = try await restarted.connect(chosen.selection, using: next, restoring: true, projectID: project.id)
        #expect(await next.calls == ["server.hello", "project.list", "account.list", "agent.inspect", "session"])
        #expect(try restarted.saved() == codex)
        #expect(try restarted.savedAccounts().count == 3)
    }

    @Test func selectingAProjectCannotRestoreRevokedTrustOrAcceptAReplacement() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let selection = try fixture.selection()
        let first = SetupPeer(selection, folder: fixture.project)
        _ = try await setup.connect(selection, using: first)
        let project = try await setup.register(fixture.project, using: first)
        for peer in [
            SetupPeer(selection, credential: "localLogin"),
            SetupPeer(selection, credential: "localLogin", trusted: false, folder: fixture.project),
            SetupPeer(
                selection, credential: "localLogin", trusted: true, projectID: "other", folder: fixture.project),
        ] {
            await #expect(throws: LocalSetupError.trustRequired) {
                try await setup.connect(selection, using: peer, restoring: true, projectID: project.id)
            }
            #expect(await peer.calls == ["server.hello", "project.list"])
        }

        let changed = SetupPeer(selection, credential: "localLogin", trusted: true, folder: fixture.project)
        try FileManager.default.moveItem(at: fixture.project, to: fixture.root.appending(path: "old"))
        try FileManager.default.createDirectory(at: fixture.project, withIntermediateDirectories: false)
        for id in [project.id, "unknown"] {
            await #expect(throws: LocalSetupError.trustRequired) {
                try await setup.connect(selection, using: changed, restoring: true, projectID: id)
            }
        }
        #expect(await changed.calls.isEmpty)
        let renewed = try await setup.register(fixture.project, using: changed)
        #expect(renewed == project)
        #expect(await changed.calls == ["server.hello", "project.list", "project.bind", "project.list"])
        #expect(try setup.savedProjects() == [project])
        _ = try await setup.connect(selection, using: changed, restoring: true, projectID: renewed.id)
    }

    @Test func simultaneousConnectionsAndRegistrationsPreserveBothLists() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let codex = try fixture.selection(.codex)
        let claude = try fixture.selection(.claude)
        let first = SetupPeer(codex, credential: "localLogin", folder: fixture.project)
        let folder = fixture.root.appending(path: "Second")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        let second = SetupPeer(
            claude, credential: "localLogin", accountID: "account-2", projectID: "project-2", folder: folder)
        async let a = setup.connect(codex, using: first)
        async let b = setup.connect(claude, using: second)
        async let c = setup.register(fixture.project, using: first)
        async let d = setup.register(folder, using: second)
        _ = try await (a, b, c, d)
        #expect(try Set(setup.savedAccounts().map(\.id)) == ["account-1", "account-2"])
        #expect(try Set(setup.savedProjects().map(\.id)) == ["project-1", "project-2"])
    }
}

extension ProjectAccessTests {
    @Test func trustChecksTheResolvedFolderAndKeepsItsCanonicalPath() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        let setup = fixture.setup
        let manager = FileManager.default
        let blocked = fixture.root.appending(path: ".ssh/child")
        let alias = fixture.root.appending(path: "Shortcut")
        let project = fixture.root.appending(path: "Café #42 %")
        try manager.createDirectory(at: blocked, withIntermediateDirectories: true)
        try manager.createDirectory(at: project, withIntermediateDirectories: false)
        try manager.createSymbolicLink(at: alias, withDestinationURL: blocked)
        let peer = SetupPeer(selection, folder: project)
        for folder in [alias, blocked, selection.executable, URL(filePath: "/")] {
            await #expect(throws: LocalSetupError.invalidProject) {
                try await setup.register(folder, using: peer)
            }
        }
        #expect(await peer.calls.isEmpty)
        try manager.removeItem(at: alias)
        try manager.createSymbolicLink(at: alias, withDestinationURL: project)
        let trusted = try await setup.register(alias, using: peer)
        let canonical = try FileIdentity.project(project).path
        #expect(trusted.url.path.utf8.elementsEqual(canonical.utf8))
        try manager.removeItem(at: alias)
        try manager.createSymbolicLink(at: alias, withDestinationURL: blocked)
        let opened = try await setup.connect(selection, using: peer, projectID: trusted.id)
        #expect(opened.projectURL == trusted.url)
    }
}
