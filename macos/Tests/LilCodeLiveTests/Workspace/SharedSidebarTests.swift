import AppKit
import DependenciesTestSupport
import LilCodeSDK
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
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

    @Test func fullProfileIndexKeepsOrganizationIndependentOfProjectAndExecution() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let setup = fixture.setup
        try await fixture.managed { service, _ in
            let reader = try await SidebarReader.open(service)
            let folder = try await setup.register(fixture.project, using: service)
            let accounts = try await makeAccounts(fixture, using: service)
            let choice = try await setup.selection(for: accounts[0].scope.accountID)
            let target = try await setup.connect(choice, using: service, restoring: true, projectID: folder.id)
            let first = try await WorkspaceAccess.connect(target, service: service)
            let second = accounts[1]
            let a = try await start("Project", on: first)
            let b = try await start("No project", on: second)
            let organizer = try await reader.organizer(using: service)
            let grant = try await organizer.currentClient()
            #expect(grant.scopes == ["read", "organize"])
            #expect(grant.projectID == nil && grant.accountID == nil)
            #expect(first.hasApproval && !second.hasApproval)
            let create = try organizer.prepareSectionCreate(name: "Icebox")
            let id = try await create.send()
            #expect(try await create.send() == id)
            let updates: [LilCodeAPI.SidebarChange] = [
                .group(.project), .thread(a, .place(.section(id, before: nil))),
                .thread(a, .pin(true)), .thread(b, .title("Elsewhere")), .thread(b, .archive(true)),
            ]
            for update in updates { try await organizer.prepareSidebarChange(update).send() }
            let catalog = try await reader.read(setup)
            let index = try #require(catalog.directory)
            #expect(index.grouping == .project && index.pinned == [a])
            // The service retains hidden membership, returning visible rows only.
            #expect(index.sections.map(\.id) == [id] && index.sections.map(\.members) == [[]])
            #expect(Set(index.order) == [a, b])
            #expect(index.entries[a]?.projectID == folder.id && index.entries[a]?.canResume == true)
            #expect(index.entries[b]?.title == "Elsewhere" && index.entries[b]?.archived == true)
            #expect(index.entries[b]?.canResume == false && index.entries[b]?.accountID == second.scope.accountID)
            let archived = try #require(catalog.history[b])
            let page = try await reader.transcript(for: archived)
            #expect(page.thread.archived && page.thread.projectID == nil)
            #expect(try await first.api.currentClient() == first.grant)
            #expect(try await second.api.currentClient() == second.grant)
            try await organizer.prepareSidebarChange(.thread(a, .pin(false))).send()
            try await organizer.prepareSidebarChange(.thread(b, .archive(false))).send()
            let restored = try await reader.read(setup)
            #expect(restored.directory?.pinned.isEmpty == true)
            #expect(restored.directory?.sections.map(\.members) == [[a]])
            #expect(restored.directory?.entries[b]?.canResume == true)
            do {
                try await first.api.prepareSidebarChange(.thread(a, .title("Denied"))).send()
                Issue.record("A conversation grant was able to organize")
            } catch LilCodeAPI.Failure.server(403, _, _) {}
        }
    }

    private func start(_ title: String, on access: WorkspaceAccess) async throws -> String {
        let input = SavedDraft(text: title, requestID: UUID().uuidString)
        let receipt = try await access.submit(access.prepare(input, threadID: nil))
        let deadline = ContinuousClock.now.advanced(by: .seconds(8))
        while try await access.api.readTranscript(id: receipt.threadID).thread.knownStatus == .running {
            try #require(ContinuousClock.now < deadline)
            try await Task.sleep(for: .milliseconds(20))
        }
        return receipt.threadID
    }

    @Test func restoredRowsAcceptTheFirstClickBeforeTheSidebarStreamStarts() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try await fixture.managed { service, _ in
            let accounts = try await makeAccounts(fixture, using: service)
            let id = try await start("Other account", on: accounts[1])
            let reader = try await SidebarReader.open(service)
            let catalog = try await reader.read(fixture.setup)
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.service = service
            app.updateCatalog(catalog)
            try app.open(accounts[0], restoring: [])
            app.observeSidebar(using: service, reader: reader)

            // A row is actionable in the same main-actor turn that exposes it.
            let window = try #require(app.windows.values.first)
            try #require(window.display.threads.contains { $0.id == id })
            window.handle(.select(id))
            try #require(window.display.selected == id && window.display.browsing)
            #expect(!window.display.canSend && window.access.scope == accounts[0].scope)
            try await eventually("The authorized thread opens without another click") {
                window.display.selected == id && window.display.canSend && window.access.scope == accounts[1].scope
            }
        }
    }

    @Test func switchingProjectsAcknowledgesTheLatestClickBeforeAnyReadAndRestoresTheEditor() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let setup = fixture.setup
        try await fixture.managed { service, _ in
            let reader = try await SidebarReader.open(service)
            let project = try await setup.register(fixture.project, using: service)
            let accounts = try await makeAccounts(fixture, using: service)
            let choice = try await setup.selection(for: accounts[0].scope.accountID)
            let target = try await setup.connect(choice, using: service, restoring: true, projectID: project.id)
            let first = try await WorkspaceAccess.connect(target, service: service)
            let second = accounts[1]
            let a = try await start("Folder message", on: first)
            let b = try await start("Other conversation", on: second)
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: setup)
            defer { app.closeHiddenWindows() }
            app.service = service
            app.sidebarReader = reader
            app.updateCatalog(try await reader.read(setup))
            try app.open(first, restoring: [.init(selected: a)])
            let window = try #require(app.windows.values.first)
            let content = try #require(window.surface.window.contentView as? Content)
            try await eventually("The first conversation is editable") {
                window.display.selected == a && window.display.canSend && window.display.threads.count == 2
            }
            let editor = content.composer.editor
            let firstID = try #require(content.model.selected)
            let secondID = try #require(content.model.threads.first { $0.id != firstID }?.id)
            editor.insertText("Only on A", replacementRange: editor.selectedRange())
            editor.setSelectedRange(NSRange(location: 2, length: 3))
            content.model.perform(.select(secondID))
            #expect(window.display.selected == b && window.display.projectID == nil)
            #expect(
                window.display.browsing && !window.locked && !window.display.canSend && !window.display.canDecide)
            #expect(content.model.current?.entries.isEmpty == true && editor.string.isEmpty)
            #expect(app.switching.isEmpty && app.opening == nil)
            let previous = try #require(window.browser.selection)
            content.model.perform(.select(firstID))
            #expect(window.display.selected == a && editor.string == "Only on A")
            #expect(window.browser.selection == nil && content.model.selected == firstID)
            window.browser.fail(previous, ServiceFailure.denied)
            #expect(window.display.selected == a && window.display.canSend)
            for _ in 0..<3 {
                content.model.perform(.select(secondID))
                content.model.perform(.select(firstID))
            }
            content.model.perform(.select(secondID))
            window.surface.window.makeFirstResponder(content.sidebar.list)
            var editorAvailableBeforeMessages = false
            let previousRefresh = content.onModelChange
            content.onModelChange = { [weak window, weak editor] in
                previousRefresh()
                if let window, window.display.selected == b, !window.display.browsing,
                    window.snapshot.phase == .connecting
                {
                    editorAvailableBeforeMessages = editor?.isEditable == true && !window.display.canSend
                }
            }
            try await eventually("The final selection owns the exact project-free grant") {
                window.display.selected == b && window.access.scope == second.scope && window.display.canSend
            }
            content.onModelChange = previousRefresh
            #expect(editorAvailableBeforeMessages)
            #expect(window.surface.window.firstResponder === content.sidebar.list)
            #expect(!window.access.hasApproval && !window.display.browsing && editor.string.isEmpty)
            window.surface.focus()
            #expect(content.model.current?.entries.count == 2)
            editor.insertText("Only on B", replacementRange: editor.selectedRange())
            content.navigate(-1)
            #expect(window.display.selected == a && editor.string == "Only on A")
            #expect(content.model.current?.entries.count == 2 && content.model.selected == firstID)
            #expect(editor.selectedRange() == NSRange(location: 2, length: 3))
            try await eventually("A returns with its original approval scope") {
                window.access.scope == first.scope && window.display.canSend
            }
            #expect(window.access.hasApproval && !window.display.browsing)
            content.navigate(1)
            #expect(window.display.selected == b && editor.string == "Only on B")
            #expect(content.model.selected == secondID && content.model.current?.entries.count == 2)
            try await eventually("B is usable without setup") {
                window.access.scope == second.scope && window.display.canSend
            }
            #expect(app.windows.count == 1 && app.panel == nil && app.opening == nil)

            let organizer = try await reader.organizer(using: service)
            try await organizer.prepareSidebarChange(.thread(a, .archive(true))).send()
            app.updateCatalog(try await reader.read(setup))
            window.handle(.select(a))
            try await eventually("An archived page is readable without switching execution grants") {
                window.display.selected == a && window.display.browsing
                    && content.model.current?.entries.count == 2
            }
            #expect(window.access.scope == second.scope && !window.display.canSend && !window.display.canDecide)
            #expect(editor.string.isEmpty && !editor.isEditable)
            window.handle(.edit(a, .init(text: "Must never cross into B")))
            content.model.perform(.send)
            #expect(window.drafts.value.threads[b]?.text == "Only on B")
            app.updateCatalog(WorkspaceCatalog(deviceID: first.scope.deviceID))
            #expect(window.browser.selection == nil && window.display.selected == b)
            #expect(!window.display.threads.contains { $0.id == a })
        }
    }

    @Test func projectBeforeFirstAccountRestoresMixedHistoryAndReplyAfterRestart() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let setup = fixture.setup
        let saved = try await fixture.managed { service, _ in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: setup)
            defer { app.closeHiddenWindows() }
            app.detectProviders = { [.codex: fixture.selection.executable] }
            app.presentSetup(restoring: true)
            try await eventually("Welcome before any accounts") { app.panel?.showsWelcome == true }
            app.panel?.welcome.start.performClick(nil)
            let draft = try #require(app.draftWindows.values.first)
            app.chooseProject = { _ in fixture.project }
            // Click before the discovery task has had a chance to start the helper.
            draft.surface.onIntent(.addProject)
            #expect(draft.choosingProject)
            try await eventually("Tool discovery") { app.catalog.harnesses.count == 3 }
            try await eventually("Add the project first") { draft.project != nil && app.switching.isEmpty }
            let project = try #require(draft.project?.id)
            #expect(try setup.saved() == nil)
            let scopes = try await makeAccounts(fixture, using: service, projectID: project)
            let first = scopes[0].scope.accountID
            let second = scopes[1].scope.accountID
            app.connectSaved(first, in: draft)
            try await eventually("The first editor starts inside the project") {
                app.windows.values.first?.display.canSend == true && app.catalog.accounts.count == 2
            }
            let window = try #require(app.windows.values.first)
            let root = try #require(window.surface.window.contentView as? Content)
            let editor = root.composer.editor
            #expect(window.display.projectID == project && window.id == draft.id)
            editor.insertText("From account two", replacementRange: editor.selectedRange())
            root.composer.identity.choose(second)
            try await eventually("Switch the same draft") {
                app.switching.isEmpty && window.access.scope.accountID == second && window.display.canSend
            }
            root.composer.send()
            try await eventually("Receive the first response") {
                window.display.selected != nil && window.display.canSend
                    && window.display.threads.first?.messages.count == 2
            }
            let thread = try #require(window.display.selected)
            editor.insertText("Reply only here", replacementRange: editor.selectedRange())
            root.composer.identity.choose(first)
            try await eventually("Start a separate conversation") {
                app.switching.isEmpty && window.display.canSend && window.display.accountID == first
            }
            #expect(editor.string.isEmpty && window.display.selected == nil)
            editor.insertText("From account one", replacementRange: editor.selectedRange())
            root.composer.send()
            try await eventually("See both conversations in the same project") {
                window.display.canSend && window.display.selected != nil && window.display.threads.count == 2
            }
            #expect(await app.safety.saveForQuit([window]) == nil)
            app.applicationWillTerminate(Notification(name: NSApplication.willTerminateNotification))
            return (windowID: window.id, project: project, account: second, thread: thread)
        }
        try await fixture.managed { service, _ in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.presentSetup(restoring: true)
            try await eventually("The project-only archive still identifies the primary editor") {
                app.windows.values.first?.display.canSend == true
            }
            let reopened = try #require(app.windows[saved.windowID])
            #expect(app.panel == nil && app.windows.count == 1 && reopened.display.projectID == nil)
            #expect(reopened.surface.input.isEmpty && reopened.display.fresh.access == .none)
            let preferred = try #require(try setup.saved()?.keyAccountID)
            #expect(preferred != saved.account)
            reopened.handle(.chooseProject(saved.project))
            try await eventually("Both titles are listed after a server restart") {
                app.switching.isEmpty && reopened.display.threads.count == 2
            }
            reopened.handle(.select(saved.thread))
            try await eventually("The original account owns this reply") {
                app.switching.isEmpty && reopened.display.accountID == saved.account && reopened.display.canSend
            }
            #expect(reopened.display.selected == saved.thread && reopened.surface.input == "Reply only here")
            reopened.handle(.newWindow)
            let other = try #require(app.windows.values.first { $0 !== reopened })
            #expect(other.surface.input.isEmpty && other.display.fresh.access == .none)
            #expect(other.id != saved.windowID && other.display.selected == nil)
            let alternate = try #require(app.catalog.accounts.first { $0.id != saved.account })
            try await eventually("The second window is ready") { other.display.canSend }
            other.handle(.chooseAccount(alternate.id))
            try await eventually("Only the new editor switches harness") {
                app.switching.isEmpty && other.display.accountID == alternate.id && other.display.canSend
            }
            // Opening a conversation never changes the default for a future draft.
            #expect(try setup.saved()?.keyAccountID == preferred)
            #expect(reopened.display.accountID == saved.account && reopened.surface.input == "Reply only here")
            #expect(await app.safety.saveForQuit(Array(app.windows.values)) == nil)
            let archive = try await app.store.load(reopened.access.scope)
            #expect(archive.first { $0.id == reopened.id }?.threads[saved.thread]?.text == "Reply only here")
        }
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
            let content = try #require(surface.window.contentView as? Content)
            let refresh = content.onModelChange
            var observed: [[String]] = []
            content.onModelChange = { [weak content] in
                refresh()
                observed.append(content?.model.connection?.state.harnesses.map(\.id) ?? [])
            }
            defer { content.onModelChange = refresh }
            content.composer.identity.choose(scopes[0].scope.accountID)
            try await eventually("Choosing another account on a conversation starts a blank chat") {
                app.switching.isEmpty && window.access.scope == scopes[0].scope && window.display.canSend
            }
            #expect(window.display.selected == nil && window.surface.input.isEmpty && app.windows.count == 1)
            #expect(!observed.isEmpty && observed.allSatisfy { $0 == initial.harnesses.map(\.id) })
            #expect(window.display.threads.contains { $0.id == receipt.threadID && $0.owner != nil })
            #expect(window.surface.canReopenDraft())
            window.handle(.reopenDraft)
            try await eventually("Explicit recovery restores an independent editor with the displaced draft") {
                app.switching.isEmpty && app.windows.count == 2
            }
            let recovered = try #require(app.windows.values.first { $0 !== window })
            #expect(recovered.surface.input == "Keep this in the first account")
            #expect(recovered.access.scope == scopes[0].scope && recovered.id != window.id)
            #expect(!surface.canReopenDraft() && window.surface.input.isEmpty)
            window.handle(.chooseProject(project.id))
            try await eventually("The new draft uses the selected project") {
                window.display.projectID == project.id && window.display.canSend && app.switching.isEmpty
            }
            #expect(window.display.threads.map(\.id) == [receipt.threadID] && window.display.fresh.access == .none)
            #expect(window.snapshot.threads.isEmpty && window.display.threads.first?.messages.isEmpty == true)
            #expect(window.access.grant.projectID == project.id)
            #expect(!surface.canReopenDraft() && recovered.surface.input == "Keep this in the first account")
            try FileManager.default.moveItem(at: fixture.project, to: fixture.root.appending(path: "old"))
            try FileManager.default.createDirectory(at: fixture.project, withIntermediateDirectories: false)
            #expect(try await reader.read(setup).projects.isEmpty)
        }
        try FileManager.default.removeItem(at: fixture.root)
    }

    @Test func sidebarEditsReachBothWindowsImmediatelyAndPersistWithTheOriginalGrants() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let setup = fixture.setup
        try await fixture.managed { service, _ in
            let reader = try await SidebarReader.open(service)
            let access = try await makeAccounts(fixture, using: service)
            let a = try await start("Travel", on: access[0])
            let b = try await start("Hiking", on: access[1])
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: setup)
            defer { app.closeHiddenWindows() }
            app.service = service
            app.sidebarReader = reader
            app.updateCatalog(try await reader.read(setup))
            try app.open(access[0], restoring: [.init(selected: a)])
            let window = try #require(app.windows.values.first)
            let first = try #require(window.surface.window.contentView as? Content)
            let draft = app.startDraft(after: window.surface)
            let second = try #require(draft.surface.window.contentView as? Content)
            let side = second.sidebar
            let editor = second.composer.editor
            editor.insertText("Unsent text", replacementRange: editor.selectedRange())
            let thread = try #require(
                side.model.threads.first { side.model.connection?.serverID(for: $0.id) == b })
            let section = ThreadSection(id: UUID(), name: "Side Projects")
            side.groupBy(.project)
            side.organize(.create(section, moving: thread.id))
            let provisional = try #require(side.model.sections.first)
            let otherID = try #require(first.model.sections.first?.id)
            side.organize(.rename(provisional.id, "Icebox"))
            side.organize(.title(thread.id, "Weekend hike"))
            #expect(first.sidebar.arrangement.grouping == .project)
            #expect(first.model.sections.map(\.name) == ["Icebox"])
            #expect(side.model.threads.first { $0.id == thread.id }?.sectionID == provisional.id)
            #expect(first.sidebar.rows.contains { $0.title == "Weekend hike" })
            #expect(first.model.current?.title != "Weekend hike" && window.display.selected == a)
            #expect(editor.string == "Unsent text" && draft.surface.window.firstResponder === editor)
            try #require(app.sidebarChanges.task != nil)
            side.promptForSection(renaming: provisional.id)
            let field = try #require(side.editor?.field.currentEditor() as? NSTextView)
            field.insertText("Someday", replacementRange: field.selectedRange())
            await app.sidebarChanges.task?.value
            let known = try #require(app.catalog.directory)
            #expect(known.sections.map(\.members) == [[b]] && known.sections.map(\.name) == ["Icebox"])
            #expect(side.model.sections.first?.id == provisional.id && first.model.sections.first?.id == otherID)
            #expect(draft.surface.window.firstResponder === field && field.string == "Someday")
            #expect(known.grouping == .project && known.entries[b]?.title == "Weekend hike")
            #expect(known.entries[b]?.accountID == access[1].scope.accountID)
            #expect(!known.sections.contains { $0.id.hasPrefix("new-") })
            #expect(app.sidebarChanges.pending.isEmpty && app.sidebarChanges.task == nil)
            let saved = try await reader.read(setup)
            #expect(saved.directory == known)
            field.doCommand(by: #selector(NSResponder.insertNewline(_:)))
            await app.sidebarChanges.task?.value
            #expect(app.catalog.directory?.sections.first?.name == "Someday")
            #expect(
                first.model.sections.first?.name == "Someday" && draft.surface.window.firstResponder === editor)
            side.organize(.pin(thread.id, true))
            await app.sidebarChanges.task?.value
            #expect(app.catalog.directory?.pinned == [b] && app.catalog.directory?.sections.first?.members == [])
            side.organize(.pin(thread.id, false))
            await app.sidebarChanges.task?.value
            #expect(app.catalog.directory?.sections.first?.members == [b])
            let current = try #require(side.model.sections.first)
            side.organize(.remove(current.id))
            await app.sidebarChanges.task?.value
            let next = try await reader.read(setup)
            #expect(
                next.directory?.sections.isEmpty == true && next.directory?.entries[b]?.title == "Weekend hike")
            #expect(window.display.selected == a && draft.input.text == "Unsent text")
            #expect(try await access[0].api.currentClient() == access[0].grant)
            #expect(try await access[1].api.currentClient() == access[1].grant)
        }
    }

    @Test func archivingAnOpenThreadMakesItReadOnlyAndRestoringPreservesItsReply() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let setup = fixture.setup
        try await fixture.managed { service, _ in
            let reader = try await SidebarReader.open(service)
            let access = try await makeAccounts(fixture, using: service)[0]
            let id = try await start("Field notes", on: access)
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: setup)
            defer { app.closeHiddenWindows() }
            app.service = service
            app.sidebarReader = reader
            app.updateCatalog(try await reader.read(setup))
            try app.open(access, restoring: [.init(selected: id)])
            let window = try #require(app.windows.values.first)
            let root = try #require(window.surface.window.contentView as? Content)
            try await eventually("The selected conversation is editable") { window.display.canSend }
            let thread = try #require(root.model.selected)
            let editor = root.composer.editor
            editor.insertText("Save for later", replacementRange: editor.selectedRange())
            root.sidebar.organize(.archive(thread, true))
            #expect(!window.display.canSend && !window.display.canDecide && !window.display.canStop)
            #expect(!editor.isEditable && window.display.selected == id)
            window.handle(.edit(id, .init(text: "Stale input")))
            #expect(window.drafts.value.threads[id]?.text == "Save for later")
            await app.sidebarChanges.task?.value
            try await eventually("The archive uses a read-only transcript") {
                window.display.browsing && root.model.current?.entries.count == 2
                    && root.model.current?.archived == true
            }
            #expect(window.display.selected == id && !editor.isEditable)
            let draft = app.startDraft(after: window.surface)
            let other = try #require(draft.surface.window.contentView as? Content)
            let prompt = other.composer.editor
            prompt.insertText("Keep separate", replacementRange: prompt.selectedRange())
            let archived = try #require(other.model.threads.first { $0.archived })
            other.model.perform(.select(archived.id))
            try await eventually("Unbound drafts can browse the archive") {
                other.model.current?.entries.count == 2 && !prompt.isEditable
            }
            root.sidebar.organize(.archive(thread, false), reveal: thread)
            #expect(!window.display.canSend && !editor.isEditable)
            #expect(other.model.selected == archived.id && !prompt.isEditable)
            await app.sidebarChanges.task?.value
            try await eventually("The original conversation and unsent reply are restored together") {
                window.display.canSend && root.model.selected == thread && editor.isEditable
                    && editor.string == "Save for later" && root.model.current?.entries.count == 2
            }
            #expect(window.access.scope == access.scope && !window.display.browsing)
            try await eventually("A restore in another window never chooses an account") {
                other.model.selected == archived.id && other.model.current?.entries.count == 2
                    && other.model.current?.archived == false && !prompt.isEditable
            }
            #expect(app.windows.count == 1 && app.draftWindows.count == 1)
            other.model.perform(.newThread)
            #expect(prompt.string == "Keep separate" && prompt.isEditable)
        }
    }

    @Test func deniedOrganizationRollsBackWithoutChangingAuthorityOrTheDraft() async throws {
        try await RustWorkspace.withWorkspace { fixture in
            let service = fixture.service
            let app = LiveApplication.hidden(
                root: fixture.profileURL.deletingLastPathComponent(), service: service)
            defer { app.closeHiddenWindows() }
            let reader = try await SidebarReader.open(service)
            app.service = service
            app.sidebarReader = reader
            let original = try await reader.read(app.setup)
            app.updateCatalog(original)
            let directory = try #require(original.directory)
            let organizer = try await reader.organizer(using: service)
            let grant = try await organizer.currentClient()
            let draft = app.startDraft()
            let root = try #require(draft.surface.window.contentView as? Content)
            let editor = root.composer.editor
            editor.insertText("Unsaved prompt", replacementRange: editor.selectedRange())
            let sidebar = root.sidebar
            try #require(sidebar.canOrganize && directory.grouping == .none)

            _ = try await fixture.simulateOtherClient("client.revoke", parameters: ["clientId": grant.clientID])
            sidebar.groupBy(.host)
            #expect(sidebar.arrangement.grouping == .host)
            await app.sidebarChanges.task?.value
            #expect(sidebar.arrangement.grouping == .none)
            #expect(app.sidebarChanges.pending.isEmpty)
            #expect(app.catalog.directory == directory)
            let checked = try await reader.read(app.setup)
            #expect(checked.directory == directory && app.sidebarReader != nil)
            #expect(editor.string == "Unsaved prompt" && draft.surface.window.firstResponder === editor)

            _ = try await fixture.simulateOtherClient(
                "client.revoke", parameters: ["clientId": directory.readerID])
            sidebar.groupBy(.project)
            await app.sidebarChanges.task?.value
            #expect(app.sidebarReader == nil && app.catalog.directory == nil)
            #expect(!sidebar.canOrganize && app.sidebarChanges.pending.isEmpty)
            #expect(draft.input.text == "Unsaved prompt" && editor.string == draft.input.text)
            #expect(draft.surface.window.firstResponder === editor && app.windows.isEmpty)
        }
    }

    @Test func competingSectionNameNeverRetargetsAnUnconfirmedEdit() throws {
        let initial = WorkspaceCatalog(
            directory: .init(
                deviceID: "device", readerID: "reader", grouping: .none, pinned: [], sections: [], entries: []))
        let queue = SidebarChanges()
        let window = UUID()
        let create = SidebarChanges.Request(window: window, edit: .create(id: "pending", name: "Later"))
        let rename = SidebarChanges.Request(window: window, edit: .rename("pending", "Icebox"))
        let optimistic = try #require(queue.enqueue(create, in: initial))
        _ = try #require(queue.enqueue(rename, in: optimistic))
        var other = initial
        other.directory?.sections = [.init(id: "another-client", name: "Later", members: [])]
        let during = try #require(queue.receive(other, readAt: .now))
        #expect(during.directory?.sections.map(\.id) == ["pending"])
        #expect(during.directory?.sections.first?.name == "Icebox")
        let after = queue.finish(create, result: .failure(ServiceFailure.changed), refresh: other, readAt: .now)
        #expect(after == other)
        #expect(queue.pending.first?.edit == .rename("pending", "Icebox"))
        let final = queue.finish(rename, result: .failure(ServiceFailure.changed), refresh: other, readAt: .now)
        #expect(final == other && queue.pending.isEmpty)
    }

    @Test func rejectingOneEditReplaysNewerEditsAndDiscardsStaleOrRevokedReads() throws {
        let initial = WorkspaceCatalog(
            directory: .init(
                deviceID: "device", readerID: "viewer", grouping: .none, pinned: [],
                sections: [.init(id: "1", name: "Active", members: [])], entries: []))
        let queue = SidebarChanges()
        let window = UUID()
        let old = SidebarChanges.Request(window: window, edit: .rename("1", "Icebox"))
        let next = SidebarChanges.Request(window: window, edit: .group(.host))
        let optimistic = try #require(queue.enqueue(old, in: initial))
        _ = try #require(queue.enqueue(next, in: optimistic))
        let before = ContinuousClock.now
        var competing = initial
        competing.directory?.sections[0].name = "Elsewhere"
        let reconciled = try #require(
            queue.finish(
                old, result: .failure(ServiceFailure.denied),
                refresh: competing, readAt: .now))
        #expect(reconciled.directory?.sections.first?.name == "Elsewhere")
        #expect(reconciled.directory?.grouping == .host)
        #expect(queue.receive(initial, readAt: before) == nil)
        #expect(queue.receive(.init(deviceID: "device"), readAt: .now)?.directory == nil)
        #expect(queue.pending.isEmpty && queue.base == nil)
        #expect(queue.finish(next, result: .success(nil), refresh: initial, readAt: .now) == nil)
    }
}
