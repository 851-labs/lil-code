import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct FirstLaunchTests {
    @Test func getStartedNeedsNoToolsOrAccountsAndOnlyExplicitNewWindowAddsAnEditor() async throws {
        _ = NSApplication.shared
        let helper = try #require(ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"])
        let root = try serviceTestDirectory()
        let suite = "lil-code-tests-" + UUID().uuidString
        let preferences = try #require(UserDefaults(suiteName: suite))
        defer { preferences.removePersistentDomain(forName: suite) }
        let setup = LocalSetup(settingsURL: root.appending(path: "Accounts.json"))
        let service = LocalService(
            helperURL: URL(filePath: helper), profileURL: root.appending(path: "profile"),
            credentials: MemoryServiceCredentials(), launch: ServiceLaunch(tools: [:]))
        func application() -> LiveApplication {
            let app = LiveApplication(
                setup: setup, store: DraftStore(directory: root.appending(path: "drafts")),
                preferences: preferences,
                makeService: { launch in
                    #expect(launch == service.launch)
                    return service
                })
            app.presentWindows = false
            app.detectProviders = { [:] }
            app.report = { _ in Issue.record("Unexpected warning") }
            app.signIn = { _ in Issue.record("Login must require an explicit action") }
            return app
        }
        let app = application()
        defer { app.closeHiddenWindows() }
        do {
            app.presentSetup(restoring: true)
            app.presentSetup(restoring: true)
            try await eventually("One welcome") { app.panel?.showsWelcome == true }
            let welcome = try #require(app.panel)
            #expect(try await service.discover() == .vacant)
            #expect(app.draftWindows.isEmpty && app.windows.isEmpty)
            #expect(welcome.window.firstResponder === welcome.welcome.start)
            welcome.welcome.start.performClick(nil)
            let draft = try #require(app.draftWindows.values.first)
            let rootView = try #require(draft.surface.window.contentView as? Content)
            let composer = rootView.composer
            #expect(app.panel == nil && draft.surface.window.firstResponder === composer.editor)
            composer.editor.insertText("First character", replacementRange: composer.editor.selectedRange())
            composer.send()
            #expect(draft.input.text == "First character" && app.windows.isEmpty)
            #expect(!rootView.model.available && rootView.model.draft.location == .local)
            #expect(composer.identity.title == "Choose Harness")
            welcome.welcome.start.performClick(nil)
            for _ in 0..<3 {
                #expect(app.applicationShouldHandleReopen(NSApp, hasVisibleWindows: false))
            }
            try await eventually("Show install help even when nothing is installed") {
                app.catalog.harnesses.count == 3
            }
            #expect(app.catalog.harnesses.allSatisfy { $0.setup == .install })
            #expect(composer.identity.options.filter { $0.detail == "Install…" }.count == 3)
            #expect(app.draftWindows.count == 1 && app.windows.isEmpty)
            #expect(try setup.saved() == nil)
            #expect(draft.surface.input == "First character")
            #expect(app.applicationShouldTerminate(NSApp) == .terminateCancel)

            composer.identity.choose("harness:claude")
            try await eventually("Missing Claude Code opens that installation guide in Accounts") {
                app.panel?.provider == .claude && app.panel?.form.installGuide.isEnabled == true
            }
            #expect(app.panel?.form.providers.selectedSegment == 1 && app.panel?.showsWelcome == false)
            app.panel?.form.back.performClick(nil)
            #expect(app.panel == nil && app.draftWindows.count == 1 && draft.surface.input == "First character")
            let folder = root.appending(path: "Project")
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
            var pickerCount = 0
            app.chooseProject = { parent in
                #expect(parent === draft.surface.window)
                pickerCount += 1
                return pickerCount == 1 ? nil : folder
            }
            rootView.sidebar.projects?.addProject.performClick(nil)
            try await eventually("Cancel the picker without adding a project") {
                pickerCount == 1 && !draft.choosingProject
            }
            #expect(try setup.savedProjects().isEmpty)
            #expect(draft.project == nil && draft.input.text == "First character")
            #expect(draft.surface.window.firstResponder === composer.editor)
            rootView.sidebar.projects?.addProject.performClick(nil)
            try await eventually("Choose a folder before selecting any account") {
                draft.project != nil && !draft.choosingProject
            }
            #expect(pickerCount == 2 && draft.surface.window.attachedSheet == nil)
            #expect(draft.surface.window.firstResponder === composer.editor)
            #expect(draft.input.access == .none && draft.input.text == "First character")
            #expect(try setup.savedAccounts().isEmpty && !rootView.model.available)
            #expect(rootView.changes == nil)
            rootView.model.perform(.access(.ask))
            rootView.actions.onPress(1)
            try await eventually("New Thread clears the folder before connecting an account") {
                draft.project == nil && !draft.choosingProject
            }
            #expect(draft.input.access == .none && draft.input.text == "First character")
            #expect(rootView.changes == nil && draft.surface.window.firstResponder === composer.editor)
            draft.surface.onIntent(.newWindow)
            let second = try #require(app.draftWindows.values.first { $0 !== draft })
            #expect(second.input.text.isEmpty && second.project == nil && second.input.access == .none)
            #expect(app.windows.isEmpty && app.draftWindows.count == 2)
            app.closeHiddenWindows()

            let returning = application()
            defer { returning.closeHiddenWindows() }
            returning.presentSetup(restoring: true)
            try await eventually("A profile with no account should skip welcome on relaunch") {
                returning.draftWindows.count == 1 && !returning.catalog.projects.isEmpty
            }
            #expect(returning.panel == nil && returning.windows.isEmpty && returning.catalog.accounts.isEmpty)
            let editor = try #require(returning.draftWindows.values.first)
            #expect(editor.project == nil && editor.input.access == .none && editor.surface.input.isEmpty)
            #expect(editor.surface.window.firstResponder is NSTextView)
            let endpoint = try await service.ensure()
            let client = try await SidebarReader.open(service)
            let snapshot = try await client.read(setup)
            #expect(snapshot.accounts.isEmpty && snapshot.history.isEmpty)
            returning.closeHiddenWindows()
            try await service.stop(instanceID: #require(endpoint.instanceID))
            try FileManager.default.removeItem(at: root)
        } catch {
            app.closeHiddenWindows()
            if case .ready(let endpoint) = try? await service.discover(), let id = endpoint.instanceID {
                try await service.stop(instanceID: id)
            }
            throw error
        }
    }
}
