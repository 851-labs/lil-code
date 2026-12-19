import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized)
struct SubscriptionAppTests {
    @Test func firstRunRequiresSignInAndPreservesSubscriptionScope() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.detectProviders = { [.codex: fixture.selection.executable] }
            app.presentSetup(restoring: true)
            try await eventually("Load setup without an account") { app.panel != nil }
            let form = try #require(app.panel?.form)
            form.send(.project(fixture.selection.project))
            form.trust.performClick(nil)
            form.allow.performClick(nil)
            form.connect.performClick(nil)
            try await eventually("Missing sign-in should return to setup") { app.opening == nil }
            #expect(app.windows.isEmpty && form.connect.isEnabled)
            #expect(form.status.stringValue.contains("codex login"))
            #expect(try fixture.setup.saved() == nil)

            try Data("{}".utf8).write(to: fixture.login)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: fixture.login.path)
            form.connect.performClick(nil)
            try await eventually("Signed-in subscription opens one window") { app.opening == nil }
            let window = try #require(app.windows.values.first)
            try await eventually("Local Chat should be ready") { window.display.canSend }
            #expect(!window.display.coding && !window.display.fresh.edit && !window.display.fresh.worktree)
            #expect(window.access.grant.scopes == ["read", "run"])
            let root = try #require(window.surface.window.contentView as? Content)
            root.model.perform(.location(.worktree))
            root.model.perform(.access(.ask))
            #expect(root.model.draft.location == .local && root.model.draft.access == .readOnly)
            root.composer.editor.insertText("Hello", replacementRange: .init(location: 0, length: 0))
            root.composer.send()
            try await eventually("Verified native response should arrive in the mounted transcript") {
                window.display.selected != nil && window.display.canSend && !window.busy
                    && window.display.threads.first?.messages.count == 2
            }
            let selected = try #require(window.display.selected)
            let transcript = try await window.access.api.readTranscript(id: selected)
            #expect(transcript.items.map(\.text) == ["Hello", "Native started"])
            #expect(transcript.thread.location.kind == "local" && transcript.thread.access == "read")
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "before\n")
        }
    }
}
