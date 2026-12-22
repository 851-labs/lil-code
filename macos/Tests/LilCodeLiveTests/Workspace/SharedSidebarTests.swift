import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized)
struct SharedSidebarTests {
    private func makeAccounts(_ fixture: ProviderFixture, using service: LocalService, projectID: String? = nil)
        async throws -> [WorkspaceAccess]
    {
        var scopes = [WorkspaceAccess]()
        for _ in 0..<2 {
            let destination = try await service.prepareKeyAccount(for: .codex)
            let account = try await service.addKeyAccount(destination, key: Data("inert-test-value".utf8))
            let choice = LocalSelection(
                provider: .codex, executable: fixture.selection.executable, keyAccountID: account.id)
            let target = try await fixture.setup.connect(choice, using: service, projectID: projectID)
            scopes.append(try await WorkspaceAccess.connect(target, service: service))
        }
        return scopes
    }

    @Test func typingWhileSwitchingAccountsStaysInOneProjectWithoutSubmitting() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let setup = fixture.setup
        try await fixture.managed { service, _ in
            let project = try await setup.register(fixture.project, using: service)
            let scopes = try await makeAccounts(fixture, using: service, projectID: project.id)
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: setup)
            defer { app.closeHiddenWindows() }
            app.service = service
            app.observeSidebar(using: service)
            try app.open(scopes[0], restoring: [])
            let window = try #require(app.windows.values.first)
            let surface = window.surface
            let root = try #require(surface.window.contentView as? Content)
            let composer = root.composer
            let editor = composer.editor
            try await eventually("Both accounts are selectable in the project") {
                window.display.canSend && window.display.accounts.count == 2 && window.display.projectAvailable
            }
            surface.focus()
            root.model.perform(.access(.ask))
            editor.insertText("First", replacementRange: editor.selectedRange())
            let next = scopes[1].scope
            composer.identity.choose(next.accountID)
            #expect(window.locked && window.display.connecting && !window.display.canSend)
            #expect(composer.identity.isHidden && !composer.connecting.isHidden)
            #expect(surface.window.firstResponder === editor && editor.isEditable)
            editor.insertText(" and second", replacementRange: editor.selectedRange())
            editor.setSelectedRange(NSRange(location: 3, length: 4))
            composer.send()
            try await eventually("The verified grant adopts the whole draft and never sends it") {
                app.switching.isEmpty && window.access.scope == next && window.display.canSend
            }
            #expect(app.windows.count == 1 && app.draftWindows.isEmpty && window.surface === surface)
            #expect(window.display.fresh.text == "First and second" && window.display.fresh.access == .ask)
            #expect(
                editor.string == "First and second" && editor.selectedRange() == NSRange(location: 3, length: 4))
            #expect(surface.window.firstResponder === editor && editor.undoManager?.canUndo == true)
            #expect(try await app.store.load(scopes[0].scope).first?.fresh == SavedDraft())
            #expect(try await app.store.load(next).first?.fresh.access == .edit)
            for access in scopes {
                #expect(try await access.api.listThreads(projectID: project.id).isEmpty)
            }
            window.showAccountNotice(WindowNotice("Previous connection failed", .setup))
            #expect(!window.display.canSend)
            composer.identity.choose(next.accountID)
            #expect(window.display.canSend && window.connectionNotice == nil)
            var disconnected = try #require(window.catalog.accounts.first { $0.id == next.accountID })
            disconnected.needsConnection = true
            app.repairAccount(disconnected, in: window.id)
            try await eventually("A disconnected API account opens the separate key flow") { app.panel != nil }
            #expect(app.panel?.form.providers.selectedSegment == 2)
            #expect(window.surface.input == "First and second")
        }
    }

    @Test func readOnlyDirectoryFindsToolsProjectsAndRoutesToTheOriginalGrant() async throws {
        let fixture = try ProviderFixture()
        let setup = fixture.setup
        try await fixture.managed { service, _ in
            let reader = try await SidebarReader.open(service)
            let initial = try await reader.read(setup)
            #expect(initial.accounts.isEmpty && initial.projects.isEmpty && initial.history.isEmpty)
            #expect(initial.harnesses.first { $0.id == "codex" }?.setup == .subscription)
            #expect(initial.harnesses.first { $0.id == "claude" }?.setup == .install)
            #expect(initial.harnesses.first { $0.id == "opencode" }?.setup == .install)
            #expect(initial.harnesses.count == LocalProvider.allCases.count)
            #expect(try setup.saved() == nil)
            let project = try await setup.register(fixture.project, using: service)
            let folders = try await reader.read(setup)
            #expect(folders.projects.map(\.id) == [project.id] && folders.accounts.isEmpty)
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: setup)
            defer { app.closeHiddenWindows() }
            let scopes = try await makeAccounts(fixture, using: service)
            app.service = service
            app.observeSidebar(using: service)
            try app.open(scopes[0], restoring: [])
            let window = try #require(app.windows.values.first)
            let surface = window.surface
            try await eventually("Both saved accounts should appear") {
                window.display.accounts.count == 2 && window.display.canSend
            }
            window.handle(.edit(nil, .init(text: "Keep this in the first account")))
            let other = scopes[1]
            let input = SavedDraft(text: "Second chat", requestID: UUID().uuidString)
            let receipt = try await other.submit(other.prepare(input, threadID: nil))
            try await eventually("An inactive account's new title should appear from the read stream") {
                window.display.threads.contains {
                    $0.id == receipt.threadID && $0.owner?.id == other.scope.accountID
                }
            }
            #expect(window.snapshot.threads.isEmpty && window.display.threads.first?.messages.isEmpty == true)
            #expect(window.display.canStop == false && window.display.canDecide == false)
            window.handle(.select(receipt.threadID))
            try await eventually("Opening a title should fetch its transcript using its original account") {
                app.switching.isEmpty && window.access.scope == other.scope
                    && window.display.selected == receipt.threadID && window.display.canSend
                    && window.display.threads.first?.messages.count == 2
            }
            #expect(window.surface === surface && app.windows.count == 1)
            #expect(window.access.grant.accountID == other.scope.accountID && window.access.grant.projectID == nil)
            #expect(window.surface.input.isEmpty)
            #expect(
                try await app.store.load(scopes[0].scope).first?.fresh.text == "Keep this in the first account")
            window.handle(.chooseProject(project.id))
            try await eventually("Chats should not appear in a project") {
                window.display.projectID == project.id && window.display.canSend && app.switching.isEmpty
            }
            #expect(window.display.threads.isEmpty && window.display.fresh.access == .none)
            #expect(window.access.grant.projectID == project.id)
            try FileManager.default.moveItem(at: fixture.project, to: fixture.root.appending(path: "old"))
            try FileManager.default.createDirectory(at: fixture.project, withIntermediateDirectories: false)
            #expect(try await reader.read(setup).projects.isEmpty)
        }
        try FileManager.default.removeItem(at: fixture.root)
    }
}
