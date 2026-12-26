import AppKit
import DependenciesTestSupport
import Testing

@testable import MisoClient
@testable import MisoLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct SubscriptionAppTests {
    @Test func settingsLoginRechecksTheSelectedToolAndPreservesTheDraft() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.detectProviders = {
                #expect(!Thread.isMainThread)
                return fixture.selection.launch.tools
            }
            app.signIn = { _ in Issue.record("Detection and Connect must never launch the login tool") }
            let draft = app.startDraft()
            let content = try #require(draft.surface.window.contentView as? Content)
            let editor = content.composer.editor
            editor.insertText("Still editing", replacementRange: editor.selectedRange())
            app.showAccounts(in: draft.id)
            await app.opening?.value
            let panel = try #require(app.panel)
            let form = panel.form
            form.executable.check.performClick(nil)
            await panel.model?.operation?.value
            try #require(form.connect.isEnabled)
            form.connect.performClick(nil)
            await app.opening?.value
            try #require(form.signIn.isEnabled && !form.signIn.isHidden)
            #expect(app.panel === panel && app.windows.isEmpty)
            app.signIn = { choice in
                #expect(choice == fixture.selection)
                try await Task.sleep(for: .seconds(10))
                Issue.record("Cancelled settings sign-in should exit")
            }
            form.signIn.performClick(nil)
            let first = try #require(panel.model?.operation)
            form.cancelSignIn.performClick(nil)
            await first.value
            #expect(first.isCancelled && form.signIn.isEnabled)
            #expect(app.windows.isEmpty && editor.string == "Still editing")
            app.signIn = { choice in
                #expect(choice == fixture.selection)
                try fixture.signIn()
            }
            form.signIn.performClick(nil)
            await panel.model?.operation?.value
            await app.opening?.value
            let window = try #require(app.windows.values.first)
            try #require(app.panel == nil && app.windows.count == 1)
            try await eventually("Verify the same subscription") { window.display.canSend }
            #expect(window.display.subscription && window.display.projectID == nil)
            #expect(window.display.fresh.text == "Still editing" && window.display.fresh.access == .none)
            #expect(try fixture.setup.saved() == fixture.selection)
        }
    }

    @Test func firstSendRequiresSignInAndPreservesSubscriptionScope() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.detectProviders = { [.codex: fixture.selection.executable] }
            app.presentSetup(restoring: true)
            try await eventually("Load setup without an account") { app.panel != nil }
            app.signIn = { _ in
                try await Task.sleep(for: .seconds(10))
                Issue.record("A canceled login should not finish")
            }
            app.panel?.welcome.start.performClick(nil)
            let pending = try #require(app.draftWindows.values.first?.surface)
            let content = try #require(pending.window.contentView as? Content)
            let editor = content.composer.editor
            #expect(content.changes == nil)
            #expect(editor.isEditable && pending.window.firstResponder === editor)
            #expect(!content.model.available && content.composer.identity.title == "Choose Harness")
            try await eventually("Discover the supported Codex harness") {
                content.composer.identity.options.contains { $0.id == "harness:codex" }
            }
            content.composer.identity.choose("harness:codex")
            #expect(content.model.connection?.state.connecting == true && !content.model.available)
            editor.insertText("Hello", replacementRange: NSRange(location: 0, length: 0))
            editor.setSelectedRange(NSRange(location: 1, length: 2))
            content.composer.send()
            #expect(pending.input == "Hello" && app.windows.isEmpty)
            try await eventually("Missing sign-in offers inline recovery without another window") {
                app.opening == nil && content.model.connection?.state.recovery == .signIn
            }
            #expect(app.windows.isEmpty && app.panel == nil && app.draftWindows.count == 1)
            #expect(try fixture.setup.saved() == nil)
            #expect(pending.window.firstResponder === editor)
            #expect(app.applicationShouldTerminate(NSApp) == .terminateCancel)
            let action = try #require(
                content.composer.controls.subviews.compactMap { $0 as? NSButton }.first {
                    $0.title == "Sign In to ChatGPT"
                })
            action.performClick(nil)
            #expect(action.title == "Cancel Sign-In")
            action.performClick(nil)
            try await eventually("Canceled login should not reconnect or discard input") {
                app.signingIn.isEmpty && content.model.connection?.state.recovery == .signIn
            }
            #expect(!FileManager.default.fileExists(atPath: fixture.login.path))
            #expect(app.windows.isEmpty && action.isEnabled && pending.input == "Hello")
            app.signIn = { choice in
                #expect(choice == fixture.selection)
                try fixture.signIn()
            }
            action.performClick(nil)
            try await eventually("Signed-in subscription opens one window") {
                app.opening == nil && app.windows.count == 1
            }
            let window = try #require(app.windows.values.first)
            try await eventually("A project-free conversation should be ready") { window.display.canSend }
            #expect(
                window.display.projectID == nil && window.display.fresh.access == .none
                    && !window.display.fresh.worktree)
            #expect(window.access.grant.scopes == ["read", "run"])
            let root = try #require(window.surface.window.contentView as? Content)
            root.model.perform(.location(.worktree))
            root.model.perform(.access(.ask))
            #expect(root.model.draft.location == .local && root.model.draft.access == .none)
            #expect(root === content && root.composer.editor === editor)
            #expect(editor.selectedRange() == NSRange(location: 1, length: 2))
            #expect(editor.string == "Hello" && editor.undoManager?.canUndo == true)
            #expect(window.display.threads.isEmpty && window.drafts.value.fresh.text == "Hello")
            #expect(app.draftWindows.isEmpty)
            root.composer.send()
            try await eventually("Verified native response should arrive in the mounted transcript") {
                window.display.selected != nil && window.display.canSend && !window.busy
                    && window.display.threads.first?.messages.count == 2
            }
            let selected = try #require(window.display.selected)
            let transcript = try await window.access.api.readTranscript(id: selected)
            #expect(transcript.entries.map(\.messageText) == ["Hello", "Native started"])
            #expect(transcript.thread.location.kind == "local" && transcript.thread.access == "none")
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "before\n")

            // Returning from a folder must open the draft even when the last
            // selection without a folder was a thread with an unfinished reply.
            try #require(root.inspectorButton).invoke()
            let inspector = try #require(root.changes)
            #expect(root.reviewing)
            editor.insertText("Reply only here", replacementRange: editor.selectedRange())
            app.chooseProject = { _ in fixture.project }
            let projects = root.context.project
            projects.choose("add")
            #expect(app.switching.isEmpty && window.display.selected == selected && root.context.isHidden)
            root.startDraft()
            projects.choose("add")
            try await eventually("Switch to a fresh project") {
                app.switching.isEmpty && window.display.projectID != nil && window.display.canSend
            }
            #expect(root.changes == nil && !root.reviewing && inspector.superview == nil)
            root.model.perform(.access(.ask))
            editor.insertText("Project only", replacementRange: editor.selectedRange())
            root.actions.onPress(1)
            try await eventually("New Thread returns to the project-free editor") {
                app.switching.isEmpty && window.display.projectID == nil && window.display.canSend
                    && !window.display.threads.isEmpty
            }
            #expect(window.display.selected == nil && root.changes == nil && editor.string.isEmpty)
            #expect(window.display.fresh.access == .none && projects.selectedID == "none")
            #expect(root.window?.firstResponder === editor && app.windows.count == 1)
            let thread = try #require(root.sidebar.visibleThreads.first)
            root.sidebar.list.activate(.thread(thread))
            #expect(window.display.selected == selected && editor.string == "Reply only here")
            #expect(root.inspectorButton != nil && root.changes == nil && !root.reviewing)
        }
    }

    @Test func oneClickOpensChatsAndIsolatesProjectDraftsAcrossWindows() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try fixture.signIn()
        try await fixture.foreground { service in
            @MainActor func makeApp() -> LiveApplication {
                let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
                app.detectProviders = { [.codex: fixture.selection.executable] }
                return app
            }
            let app = makeApp()
            defer { app.closeHiddenWindows() }
            app.presentSetup(restoring: true)
            try await eventually("First launch presents the welcome") { app.panel != nil }
            let welcome = try #require(app.panel?.welcome)
            welcome.start.performClick(nil)
            let surface = try #require(app.draftWindows.values.first?.surface)
            let content = try #require(surface.window.contentView as? Content)
            let editor = content.composer.editor
            #expect(surface.window.firstResponder === editor)
            #expect(app.windows.isEmpty && !content.model.available && content.composer.identity.isEnabled)
            editor.insertText("First keystrokes", replacementRange: NSRange(location: 0, length: 0))
            content.composer.send()
            try await eventually("Show the installed harness before it has an account") {
                content.composer.identity.options.contains { $0.id == "harness:codex" }
            }
            #expect(try fixture.setup.saved() == nil)
            content.composer.identity.choose("harness:codex")
            try await eventually("The same window becomes ready without sending") {
                app.windows.values.first?.display.canSend == true
            }
            let first = try #require(app.windows.values.first)
            #expect(first.surface === surface && app.panel == nil)
            #expect(editor.string == "First keystrokes" && first.drafts.value.fresh.text == editor.string)
            #expect(first.display.projectID == nil && first.display.threads.isEmpty)
            #expect(first.display.projects.isEmpty && first.display.fresh.access == .none)
            first.newWindow()
            let second = try #require(app.windows.values.first { $0 !== first })
            try await eventually("Second chat is independent") { second.display.canSend }
            #expect(second.surface.input.isEmpty && second.display.fresh.access == .none)
            app.chooseProject = { _ in nil }
            content.model.perform(.addProject)
            try await eventually("Cancel the folder picker") { app.switching.isEmpty }
            #expect(first.display.projects.isEmpty && editor.string == "First keystrokes")
            #expect(try fixture.setup.savedProjects().isEmpty)
            app.chooseProject = { _ in fixture.project }
            content.context.project.choose("add")
            try #require(first.display.choosingProject && editor.isEditable)
            editor.insertText(" while checking", replacementRange: editor.selectedRange())
            editor.setSelectedRange(.init(location: 2, length: 3))
            try await eventually("The chosen project is visible with a fresh composer") {
                first.display.projectID != nil && first.display.canSend
            }
            let projectID = try #require(first.display.projectID)
            #expect(editor.string == "First keystrokes while checking" && first.display.fresh.access == .none)
            #expect(
                editor.selectedRange() == .init(location: 2, length: 3) && surface.window.firstResponder === editor
            )
            let canonical = try FileIdentity.project(fixture.project)
            #expect(first.display.projectPath == canonical.path)
            content.model.perform(.access(.ask))
            editor.insertText(
                "For this folder", replacementRange: NSRange(location: 0, length: editor.string.utf16.count))
            #expect(content.model.draft.access == .ask && first.drafts.value.fresh.access == .edit)
            #expect(second.display.fresh.access == .none && second.display.projectID == nil)
            second.navigate(.project(projectID))
            try await eventually("Opening the same project grants nothing in window two") {
                second.display.projectID == projectID && second.display.canSend
            }
            #expect(second.surface.input.isEmpty && second.display.fresh.access == .none)
            content.actions.onPress(1)
            try await eventually("Chats preserve their own draft") {
                first.display.projectID == nil && first.display.canSend
            }
            #expect(editor.string.isEmpty && first.display.fresh.access == .none)
            content.context.project.choose("folder:" + projectID)
            try await eventually("Restore the exact project's draft") {
                first.display.projectID == projectID && first.display.canSend
            }
            #expect(editor.string == "For this folder" && first.display.fresh.access == .ask)
            #expect(second.surface.input.isEmpty && second.display.fresh.access == .none)
            content.actions.onPress(1)
            try await eventually("Start another project-free draft") {
                first.display.projectID == nil && first.display.canSend
            }
            editor.insertText("Independent draft", replacementRange: editor.selectedRange())
            try await first.drafts.flush()
            try await second.drafts.flush()
            app.closeHiddenWindows()

            let reopened = makeApp()
            defer { reopened.closeHiddenWindows() }
            reopened.presentSetup(restoring: true)
            try await eventually("Restore a verified account without another click") {
                reopened.windows[first.id]?.display.canSend == true
            }
            let restored = try #require(reopened.windows[first.id])
            #expect(reopened.panel == nil && restored.display.projectID == nil)
            #expect(restored.surface.input == "Independent draft" && restored.display.fresh.access == .none)
            #expect(restored.display.projects.map(\.id) == [projectID])
            #expect(reopened.windows.count == 1 && reopened.draftWindows.isEmpty)
            #expect(try await reopened.store.load(restored.access.scope).contains { $0.id == second.id })
        }
    }
}
