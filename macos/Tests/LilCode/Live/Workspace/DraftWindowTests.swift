import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct DraftWindowTests {
    @Test func earlyTypingDuringRestoreKeepsBothDraftsThroughAnotherLaunch() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try await fixture.managed { service, _ in
            let setup = fixture.setup
            let prepared = try await service.prepareKeyAccount(for: .codex)
            let account = try await service.addKeyAccount(prepared, key: Data("inert-test-value".utf8))
            let choice = LocalSelection(
                provider: .codex, executable: fixture.selection.executable, keyAccountID: account.id)
            var original: UUID?
            for launch in 0..<3 {
                let app = LiveApplication.hidden(root: fixture.root, service: service, setup: setup)
                defer { app.closeHiddenWindows() }
                if launch == 2 {
                    app.presentSetup(restoring: true)
                } else {
                    let start = app.startDraft()
                    app.connect(choice, restoring: launch == 1, in: start.id)
                    if launch == 1 {
                        let root = try #require(start.surface.window.contentView as? Content)
                        let editor = root.composer.editor
                        try #require(editor.isEditable && !root.model.available)
                        editor.insertText("Second draft", replacementRange: editor.selectedRange())
                        #expect(start.input.text == "Second draft")
                    }
                }
                try await eventually("A single editor should finish connecting") {
                    app.windows.count == 1 && app.windows.values.first?.display.canSend == true
                }
                let primary = try #require(app.windows.values.first)
                let root = try #require(primary.surface.window.contentView as? Content)
                let editor = root.composer.editor
                if launch == 0 {
                    original = primary.id
                    editor.insertText("First draft", replacementRange: editor.selectedRange())
                    #expect(!primary.surface.canReopenDraft())
                } else {
                    #expect(primary.id == original && primary.surface.input == "Second draft")
                    #expect(primary.surface.canReopenDraft() && primary.display.recovery == .reopenDraft)
                }
                if launch == 2 {
                    let action = try #require(
                        root.composer.controls.subviews.compactMap { $0 as? NSButton }
                            .first { $0.title == "Reopen Saved Draft" })
                    try #require(action.isEnabled && !action.isHidden)
                    action.performClick(nil)
                    try await eventually("Only the explicit recovery action opens a second editor") {
                        app.windows.count == 2 && app.switching.isEmpty
                    }
                    let previous = try #require(app.windows.values.first { $0 !== primary })
                    #expect(previous.surface.input == "First draft" && previous.id != original)
                    #expect(
                        previous.access.scope == primary.access.scope && previous.display.fresh.access == .none)
                    #expect(!primary.surface.canReopenDraft() && primary.surface.input == "Second draft")
                    #expect(try await primary.access.api.listThreads().isEmpty)
                    #expect(primary.display.recovery == nil)
                }
                #expect(await app.safety.saveForQuit(Array(app.windows.values)) == nil)
                app.applicationWillTerminate(Notification(name: NSApplication.willTerminateNotification))
            }
        }
    }
}
