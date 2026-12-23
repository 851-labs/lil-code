import AppKit
import DependenciesTestSupport
import LilCodeSDK
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor private final class TestUpdates: UpdateCommands {
    var mayQuit = true
    var quitChecks = 0
    func start() {}
    func makeMenuItem() -> NSMenuItem {
        NSMenuItem(title: "Check for Updates…", action: nil, keyEquivalent: "")
    }
    func canTerminate() -> Bool {
        quitChecks += 1
        return mayQuit
    }
}

@MainActor @Test func devNeverConstructsTheUpdateController() {
    let updater = TestUpdates()
    var starts = 0
    func make() -> any UpdateCommands {
        starts += 1
        return updater
    }
    #expect(AppEdition.development.updater(make) == nil)
    #expect(starts == 0)
    #expect(AppEdition.production.updater(make) === updater)
    #expect(starts == 1)
}

@MainActor @Test func projectPickerAddsOneFolder() {
    _ = NSApplication.shared
    let picker = ProjectPicker.makePanel()
    #expect(picker.canChooseDirectories && !picker.canChooseFiles && !picker.allowsMultipleSelection)
    #expect(picker.prompt == "Add Project")
    #expect(picker.message.contains("no project access"))
}

extension LiveApplication {
    @MainActor static func hidden(
        root: URL, service: LocalService, setup: LocalSetup? = nil
    ) -> LiveApplication {
        _ = NSApplication.shared
        let app = LiveApplication(
            setup: setup ?? LocalSetup(settingsURL: root.appending(path: "selection.json")),
            store: DraftStore(directory: root.appending(path: "drafts")),
            makeService: { launch in
                #expect(launch == service.launch)
                return service
            })
        app.presentWindows = false
        app.detectProviders = { [:] }
        app.report = { _ in Issue.record("Unexpected application warning") }
        return app
    }

    @MainActor func closeHiddenWindows() {
        precondition(!presentWindows)
        opening?.cancel()
        sidebarUpdates?.cancel()
        discovery?.cancel()
        for task in signingIn.values { task.cancel() }
        for draft in Array(draftWindows.values) { draft.surface.window.close() }
        panel?.close()
        for window in Array(windows.values) { window.surface.window.close() }
    }
}

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct ApplicationFlowTests {
    @Test func menuWindowsReconnectTogetherAndRespectLastWindowVeto() async throws {
        try await RustWorkspace.withWorkspace { fixture in
            let app = LiveApplication.hidden(
                root: fixture.profileURL.deletingLastPathComponent(), service: fixture.service)
            defer { app.closeHiddenWindows() }
            let updates = TestUpdates()
            app.updates = updates
            let access = try await fixture.access()
            try app.open(access, restoring: [])
            let first = try #require(app.windows.values.first)
            let previous = NSApp.windowsMenu
            defer { NSApp.windowsMenu = previous }
            for bar in [app.setupMenus(), first.surface.menus()] {
                let menu = try #require(bar.items.first?.submenu)
                let visible = menu.items.filter { !$0.isHidden }
                #expect(visible.prefix(2).map(\.title) == ["Settings…", "Check for Updates…"])
                let settings = menu.items.filter { $0.title == "Settings…" }
                try #require(settings.map(\.keyEquivalent) == [".", ","])
                #expect(settings.allSatisfy { $0.keyEquivalentModifierMask == .command })
                #expect(!settings[0].isHidden && settings[1].isHidden && settings[1].allowsKeyEquivalentWhenHidden)
                #expect(settings[0].action != nil && settings[0].action == settings[1].action)
                #expect(settings[0].target != nil && settings[0].target === settings[1].target)
            }
            for _ in 1..<4 { first.handle(.newWindow) }
            let all = Array(app.windows.values)
            try #require(all.count == 4)
            let old = first.feed
            try await eventually("All app windows should use the same scoped connection") {
                all.allSatisfy { $0.feed === old && $0.display.canSend }
            }
            let roots = try all.map { try #require($0.surface.window.contentView as? Content) }
            #expect(roots.allSatisfy { $0.preferences === app.displayPreferences })
            roots[0].sidebar.toggleProperty(.timestamp)
            try await eventually("Every connected sidebar should follow the same preference") {
                roots.allSatisfy { !$0.sidebar.showTimestamps }
            }
            let editors = roots.map { $0.composer.editor }
            for (i, editor) in editors.enumerated() {
                editor.insertText("Unsent \(i)", replacementRange: .init(location: 0, length: 0))
            }
            for window in all { window.handle(.recover(.reconnect)) }
            #expect(app.reconnecting.count == 1)
            try await eventually("Retire the old stream and reattach every window once") {
                app.reconnecting.isEmpty && first.feed !== old
                    && all.allSatisfy { $0.feed === first.feed && $0.display.canSend }
            }
            for (i, window) in all.enumerated() {
                let content = try #require(window.surface.window.contentView as? Content)
                #expect(content.composer.editor === editors[i])
                #expect(window.surface.input == "Unsent \(i)")
            }
            #expect(try await fixture.api.listThreads(projectID: fixture.projectID).isEmpty)
            updates.mayQuit = false
            for window in all where window !== first { window.surface.window.performClose(nil) }
            try await eventually("Sibling closes must save and release their window owners") {
                app.windows.count == 1 && app.closing.isEmpty
            }
            #expect(updates.quitChecks == 0)
            first.surface.window.performClose(nil)
            #expect(app.windows[first.id] === first && updates.quitChecks == 1)
            #expect(app.applicationShouldTerminate(NSApp) == .terminateCancel)
            #expect(updates.quitChecks == 2)
            updates.mayQuit = true
            first.surface.window.performClose(nil)
            try await eventually("The final window should close after the draft flush") { app.windows.isEmpty }
            let restored = try await app.store.load(access.scope)
            #expect(Set(restored.map(\.fresh.text)) == Set((0..<4).map { "Unsent \($0)" }))
            #expect(try await fixture.service.discover() == .ready(access.session.endpoint))
        }
    }

    @Test func explicitAPIAccountReopensTrustedProjectThreadAndDraft() async throws {
        let fixture = try ProviderFixture()
        try fixture.trackMarker()
        let saved = try await fixture.managed { service, _ in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.detectProviders = { [.codex: fixture.selection.executable] }
            app.presentSetup(restoring: true)
            try await eventually("First run should display account setup") { app.panel != nil }
            app.panel?.welcome.start.performClick(nil)
            let initial = try #require(app.draftWindows.values.first)
            initial.surface.onIntent(.addAccount)
            try await eventually("Open Settings to Accounts") { app.panel?.showsWelcome == false }
            let form = try #require(app.panel?.form)
            form.send(.apiBilling)
            form.load.performClick(nil)
            try await eventually("A fresh profile starts without API accounts") { app.opening == nil }
            try #require(form.accounts.numberOfItems == 1 && form.addAccount.isEnabled)
            form.addAccount.performClick(nil)
            try await eventually("Prepare an account on this exact server") { app.opening == nil }
            let sheet = try #require(app.panel?.accountSheet)
            sheet.key.stringValue = "inert-test-value"
            sheet.billing.performClick(nil)
            #expect(!sheet.save.isEnabled)
            sheet.sharing.performClick(nil)
            try #require(sheet.save.isEnabled)
            #expect(try await fixture.setup.keyAccounts(for: .codex, using: service).isEmpty)
            sheet.save.performClick(nil)
            try await eventually("Confirm the private write and reload public account metadata") {
                app.opening == nil && app.panel?.accountSheet == nil
            }
            try #require(form.accounts.numberOfItems == 2 && form.accounts.item(at: 1)?.title == "Codex API 1")
            #expect(sheet.key.stringValue.isEmpty && !sheet.save.isEnabled)
            #expect(form.allow.state == .off)
            #expect(try fixture.setup.saved() == nil)
            #expect(app.windows.isEmpty)
            #expect(!form.connect.isEnabled && form.accounts.indexOfSelectedItem == 0)
            let accountID = try #require(form.accounts.item(at: 1)?.representedObject as? String)
            form.send(.account(accountID))
            form.allow.performClick(nil)
            form.connect.performClick(nil)
            try await eventually("Connect should open the real workspace") { app.opening == nil }
            let window = try #require(app.windows.values.first)
            #expect(app.panel == nil && window.access.scope.accountID == accountID)
            #expect(window.display.accountName == "Codex API 1")
            #expect(window.surface === initial.surface && app.windows.count == 1 && app.draftWindows.isEmpty)
            let settings = try Data(contentsOf: fixture.setup.settingsURL)
            #expect(settings.range(of: Data("inert-test-value".utf8)) == nil)
            try await eventually("The explicitly selected API account can send") { window.display.canSend }
            #expect(try await window.access.api.listThreads(projectID: window.access.scope.projectID).isEmpty)
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "before\n")
            let root = try #require(window.surface.window.contentView as? Content)
            #expect(!window.display.subscription && window.display.projectID == nil)
            app.chooseProject = { _ in fixture.project }
            root.model.perform(.addProject)
            try await eventually("Choosing the folder registers the project") {
                app.switching.isEmpty && window.display.projectID != nil && window.display.canSend
            }
            let projectID = try #require(window.display.projectID)
            #expect(root.model.draft.access == .none)
            root.model.perform(.access(.ask))
            root.composer.editor.insertText("Edit marker", replacementRange: .init(location: 0, length: 0))
            root.composer.send()
            try await eventually("The provider needs permission to write to the selected project") {
                window.display.canDecide && !window.busy
            }
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "before\n")
            window.confirm = { _, details, allow, reply in
                let expected = allow && details.contains("fixture.txt") && details.contains(fixture.project.path)
                #expect(expected)
                reply(expected)
            }
            root.transcript.footer.primary.performClick(nil)
            try await eventually("The service should report a real, completed provider turn and file patch") {
                window.display.canSend && window.display.selected != nil && !window.busy
                    && window.display.threads.first?.files.first?.patch.contains("+after") == true
            }
            let selected = try #require(window.display.selected)
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "after\n")
            root.composer.editor.insertText("Follow up later", replacementRange: .init(location: 0, length: 0))
            #expect(await app.safety.saveForQuit([window]) == nil)
            return (window.id, selected, accountID, projectID)
        }
        try await fixture.managed { service, _ in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.presentSetup(restoring: true)
            try await eventually("Restore the last verified account without new consent") { app.opening == nil }
            let window = try #require(app.windows[saved.0])
            #expect(app.panel == nil && window.display.projectID == nil)
            try await eventually("List the saved conversation across projects") {
                window.display.threads.contains { $0.id == saved.1 }
            }
            window.handle(.select(saved.1))
            try await eventually("The existing prompt and response should appear with the newer draft") {
                window.display.canSend && window.surface.input == "Follow up later"
                    && (window.display.threads.first?.messages.count ?? 0) >= 2
            }
            #expect(
                window.display.selected == saved.1 && window.access.scope.accountID == saved.2
                    && window.display.projectID == saved.3)
            #expect(try await window.access.api.readTranscript(id: saved.1).turns.count == 1)
        }
        try FileManager.default.removeItem(at: fixture.root)
    }
}
