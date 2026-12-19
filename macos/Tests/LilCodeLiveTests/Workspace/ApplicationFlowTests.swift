import AppKit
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
        panel?.close()
        for window in Array(windows.values) { window.surface.window.close() }
    }
}

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized)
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
            let menu = try #require(first.surface.menus().items.first?.submenu)
            let visible = menu.items.filter { !$0.isHidden }
            #expect(visible.prefix(2).map(\.title) == ["Settings…", "Check for Updates…"])
            #expect(app.setupMenus().items.first?.submenu?.items[1].title == "Check for Updates…")
            for _ in 1..<4 { first.handle(.newWindow) }
            let all = Array(app.windows.values)
            try #require(all.count == 4)
            let old = first.feed
            try await eventually("All app windows should use the same scoped connection") {
                all.allSatisfy { $0.feed === old && $0.display.canSend }
            }
            let editors = try all.map {
                try #require(($0.surface.window.contentView as? Content)?.composer.editor)
            }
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

    @Test func codingSetupUsesChosenAccountAndReopensRealThreadAndDraft() async throws {
        let fixture = try ProviderFixture()
        try fixture.trackMarker()
        let saved = try await fixture.managed { service, instance in
            try await fixture.seedCodingAccount(instanceID: instance)
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.detectProviders = { [.codex: fixture.selection.executable] }
            app.presentSetup(restoring: true)
            try await eventually("First run should display account setup") { app.panel != nil }
            let form = try #require(app.panel?.form)
            form.send(.mode(.coding))
            form.send(.project(fixture.selection.project))
            form.load.performClick(nil)
            try await eventually("Setup should finish loading the existing API account") { app.opening == nil }
            try #require(form.accounts.numberOfItems == 2 && form.accounts.item(at: 1)?.title == "Fixture")
            #expect(!form.connect.isEnabled && form.accounts.indexOfSelectedItem == 0)
            let accountID = try #require(form.accounts.item(at: 1)?.representedObject as? String)
            form.send(.account(accountID))
            form.trust.performClick(nil)
            form.allow.performClick(nil)
            form.connect.performClick(nil)
            try await eventually("Connect should open the real workspace") { app.opening == nil }
            let window = try #require(app.windows.values.first)
            #expect(app.panel == nil && window.access.scope.accountID == accountID)
            #expect(window.display.accountName == "API · Fixture")
            try await eventually("A coding account can send") { window.display.canSend }
            let root = try #require(window.surface.window.contentView as? Content)
            root.composer.editor.insertText("Edit marker", replacementRange: .init(location: 0, length: 0))
            root.composer.send()
            try await eventually("The service should report a real, completed provider turn and file patch") {
                window.display.canSend && window.display.selected != nil && !window.busy
                    && window.display.threads.first?.files.first?.patch.contains("+after") == true
            }
            let selected = try #require(window.display.selected)
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "after\n")
            root.composer.editor.insertText("Follow up later", replacementRange: .init(location: 0, length: 0))
            #expect(await app.safety.saveForQuit([window]) == nil)
            return (window.id, selected, accountID)
        }
        try await fixture.managed { service, _ in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.presentSetup(restoring: true)
            try await eventually("Restore the last verified account without new consent") { app.opening == nil }
            let window = try #require(app.windows[saved.0])
            try await eventually("The existing prompt and response should appear with the newer draft") {
                window.display.canSend && window.surface.input == "Follow up later"
                    && window.display.threads.first?.messages.count == 2
            }
            #expect(window.display.selected == saved.1 && window.access.scope.accountID == saved.2)
            #expect(try await window.access.api.readTranscript(id: saved.1).turns.count == 1)
        }
        try FileManager.default.removeItem(at: fixture.root)
    }
}
