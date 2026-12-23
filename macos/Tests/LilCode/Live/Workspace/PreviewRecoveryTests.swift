import AppKit
import DependenciesTestSupport
import Synchronization
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct PreviewRecoveryTests {
    /// A rebuilt preview can see that an item exists, but only a click
    /// may read it. Every item here belongs to the fixture's memory store.
    private final class SavedItems: ServiceCredentialsStore {
        let saved: any ServiceCredentialsStore
        let interactive: Bool
        private let reads = Mutex([String]())
        var count: Int { reads.withLock { $0.count } }
        var distinct: Int { reads.withLock { Set($0).count } }

        init(_ saved: any ServiceCredentialsStore, interactive: Bool) {
            self.saved = saved
            self.interactive = interactive
        }

        func load(key: String) throws -> Data? {
            guard let value = try saved.load(key: key) else { return nil }
            reads.withLock { $0.append(key) }
            guard interactive else { throw ServiceFailure.credentials }
            return value
        }

        func insert(_ data: Data, key: String) throws -> Bool {
            Issue.record("Recovery must reuse the existing grant")
            throw ServiceFailure.credentials
        }

        func replace(_ data: Data, key: String) throws {
            Issue.record("Attaching to the foreground fixture must not replace its credentials")
            throw ServiceFailure.credentials
        }
    }

    @Test func rebuiltPreviewRecoversTheAccountThenTheSavedProjectInPlace() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try fixture.signIn()
        let saved = try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.connect(fixture.selection, in: app.startDraft().id)
            await app.opening?.value
            let window = try #require(app.windows.values.first)
            try await eventually("Open a project-free subscription draft") { window.display.canSend }
            let chats = window.access.scope
            let content = try #require(window.surface.window.contentView as? Content)
            let editor = content.composer.editor
            editor.insertText("Without a folder", replacementRange: editor.selectedRange())
            app.chooseProject = { _ in fixture.project }
            window.surface.onIntent(.addProject)
            try await eventually("Open the selected folder with its own grant") {
                app.switching.isEmpty && window.access.scope.projectID != nil && window.display.canSend
            }
            content.model.perform(.access(.readOnly))
            editor.insertText("Only in this folder", replacementRange: editor.selectedRange())
            try #require(window.access.scope.projectBinding != nil && window.drafts.value.fresh.access == .read)
            try #require(await app.safety.saveForQuit([window]) == nil)
            return (id: window.id, chats: chats, project: window.access.scope)
        }

        let silent = SavedItems(fixture.profile.store, interactive: false)
        let prompt = SavedItems(fixture.profile.store, interactive: true)
        let preview = PreviewCredentials(silent: silent, interactive: prompt)
        try await fixture.foreground(credentials: preview) { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.previewCredentials = preview
            app.presentSetup(restoring: true)
            await app.opening?.value
            await app.opening?.value
            let draft = try #require(app.draftWindows.values.first)

            // The device, profile, conversation grant and sidebar grant
            // each require their own action on the same editor.
            for allowed in 0..<4 {
                try #require(draft.notice == .allowKeychain && preview.needsApproval)
                #expect(app.windows.isEmpty && app.draftWindows.count == 1 && app.panel == nil)
                #expect(prompt.count == allowed && silent.count == allowed + 1)
                draft.surface.onIntent(.recover(.reconnect))
                await app.opening?.value
                try #require(prompt.count == allowed + 1 && prompt.distinct == prompt.count)
            }

            let window = try #require(app.windows[saved.id])
            try await eventually("Resume the original subscription in the same window") { window.display.canSend }
            #expect(window.surface === draft.surface && app.windows.count == 1 && app.draftWindows.isEmpty)
            #expect(window.access.scope == saved.chats && window.surface.input == "Without a folder")
            #expect(!preview.needsApproval && window.access.grant.scopes == ["read", "run"])

            let project = try #require(saved.project.projectID)
            window.surface.onIntent(.chooseProject(project))
            await app.switching[window.id]?.value
            try #require(
                window.display.recovery == .reconnect && window.display.notice == "Allow Keychain Access…")
            #expect(window.access.scope == saved.chats && window.surface.input == "Without a folder")
            #expect(prompt.count == 4 && silent.count == 5 && preview.needsApproval)

            window.surface.onIntent(.recover(.reconnect))
            try await eventually("Resume the selected project after approving only its grant") {
                app.switching.isEmpty && window.display.projectID == project && window.display.canSend
            }
            #expect(app.windows[saved.id] === window && app.windows.count == 1 && app.panel == nil)
            #expect(window.access.scope == saved.project && window.display.accountID == saved.chats.accountID)
            #expect(window.display.projectBinding == saved.project.projectBinding && window.access.isSubscription)
            #expect(window.access.grant.scopes == ["read", "run", "approve"])
            #expect(window.surface.input == "Only in this folder" && window.display.fresh.access == .readOnly)
            #expect(prompt.count == 5 && prompt.distinct == 5 && !preview.needsApproval)
            #expect(window.display.recovery == nil)
        }
    }
}
