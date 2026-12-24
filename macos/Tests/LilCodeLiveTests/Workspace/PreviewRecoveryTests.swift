import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct PreviewRecoveryTests {
    /// Only the controller and device registration are available after
    /// an update. Old per-grant items must never trigger a password prompt.
    private struct SavedItems: ServiceCredentialsStore {
        let saved: any ServiceCredentialsStore

        func load(key: String) throws -> Data? {
            guard !key.hasPrefix("grant-") else {
                Issue.record("Reopening an account or project must not read a legacy token")
                throw ServiceFailure.credentials
            }
            return try saved.load(key: key)
        }

        func insert(_ data: Data, key: String) throws -> Bool {
            Issue.record("Recovery must not create a Keychain item")
            throw ServiceFailure.credentials
        }

        func replace(_ data: Data, key: String) throws {
            Issue.record("Attaching to the foreground fixture must not replace its credentials")
            throw ServiceFailure.credentials
        }
    }

    @Test func savedAccountAndProjectReopenInPlaceWithoutAnExtraAction() async throws {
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
            #expect(editor.string == "Without a folder" && window.display.fresh.access == .none)
            content.model.perform(.access(.readOnly))
            editor.insertText(
                "Only in this folder", replacementRange: NSRange(location: 0, length: editor.string.utf16.count))
            try #require(window.access.scope.projectBinding != nil && window.drafts.value.fresh.access == .read)
            try #require(await app.safety.saveForQuit([window]) == nil)
            let projectScope = window.access.scope
            content.startDraft()
            try await eventually("Start the independent draft") {
                app.switching.isEmpty && window.display.projectID == nil && window.display.canSend
            }
            editor.insertText("Without a folder", replacementRange: editor.selectedRange())
            try #require(await app.safety.saveForQuit([window]) == nil)
            return (id: window.id, chats: chats, project: projectScope)
        }

        try await fixture.foreground(credentials: SavedItems(saved: fixture.profile.store)) { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.presentSetup(restoring: true)
            await app.opening?.value
            await app.opening?.value
            let window = try #require(app.windows[saved.id])
            try await eventually("Resume the original subscription in the same window") { window.display.canSend }
            #expect(app.panel == nil && app.windows.count == 1 && app.draftWindows.isEmpty)
            #expect(window.access.scope == saved.chats && window.surface.input == "Without a folder")
            #expect(window.access.grant.scopes == ["read", "run"])

            let project = try #require(saved.project.projectID)
            #expect(window.display.notice == nil && window.display.recovery == nil)
            let content = try #require(window.surface.window.contentView as? Content)
            let row = try #require(content.context.project.options.first { $0.id == "folder:" + project })
            #expect(row.symbol == "folder")
            let editor = content.composer.editor
            editor.insertText("", replacementRange: NSRange(location: 0, length: editor.string.utf16.count))
            content.context.project.choose(row.id)
            try await eventually("Resume the project directly from the picker") {
                app.switching.isEmpty && window.display.projectID == project && window.display.canSend
            }
            #expect(app.windows[saved.id] === window && app.windows.count == 1 && app.panel == nil)
            #expect(window.access.scope == saved.project && window.display.accountID == saved.chats.accountID)
            #expect(window.display.projectBinding == saved.project.projectBinding && window.access.isSubscription)
            #expect(window.access.grant.scopes == ["read", "run", "approve"])
            #expect(window.surface.input == "Only in this folder" && window.display.fresh.access == .readOnly)
            #expect(window.display.notice == nil && window.display.recovery == nil)
        }
    }
}
