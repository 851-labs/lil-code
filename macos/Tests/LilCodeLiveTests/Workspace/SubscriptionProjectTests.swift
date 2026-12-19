import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

/// The bundled-helper cases use a foreground Rust server and fixture CLI.
/// A separate in-memory Claude peer exercises the positive UI path without
/// touching Keychain or relaxing the host's code-signature requirement.
@MainActor
@Suite(.serialized)
struct SubscriptionProjectTests {
    @Test(.enabled(if: RustWorkspace.enabled)) func codexChatGPTProjectCodingWithBundledHelper() async throws {
        try await exerciseProject(worktree: false)
    }

    @Test(.enabled(if: RustWorkspace.enabled)) func codexChatGPTNewWorktreeWithBundledHelper() async throws {
        try await exerciseProject(worktree: true)
    }

    // A refused native login is a required result on macOS. The separate
    // scripted-server test covers a successful flow without a personal login.
    @Test(.enabled(if: RustWorkspace.enabled)) func claudeCodeProjectCodingWithBundledHelper() async throws {
        let fixture = try ProviderFixture(provider: .claude)
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            let form = try await connect(app, fixture)
            #expect(app.windows.isEmpty && app.panel != nil && form.connect.isEnabled)
            #expect(form.status.stringValue.contains("signed native Claude Code"))
            #expect(try fixture.setup.saved() == nil)
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "before\n")

            // The offline probe succeeded. The login probe is the one that
            // failed, rather than the file being missing or malformed.
            let endpoint = try await service.ensure()
            let instance = try #require(endpoint.instanceID)
            let owner = SetupOwner(service: service, instanceID: instance)
            let id = try await owner.account(for: .claude, restoring: nil)
            let input = try JSONEncoder().encode(["agent": "claude", "accountId": id])
            let data = try await service.ownerCall("agent.inspect", body: input, instanceID: instance)
            let report = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
            #expect(report["version"] as? String == "2.1.99")
            #expect(report["available"] as? Bool == true && report["ready"] as? Bool == false)
            #expect(report["status"] as? String == "invalidExecutable")
        }
    }

    @Test func claudeCodeProjectCodingWithScriptedServer() async throws {
        _ = NSApplication.shared
        let directory = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let server = ClaudeProjectScript()
        let access = try await server.workspace(root: directory)
        let window = LiveWindow(
            access: access, feed: access.feed(), store: DraftStore(directory: directory.appending(path: "drafts")),
            saved: SavedWindow(fresh: .init(access: .edit, baseBranch: "HEAD")))
        defer {
            window.disconnect()
            window.surface.window.close()
        }
        let root = try #require(window.surface.window.contentView as? Content)
        try await eventually("Scripted project should be ready") { window.display.canSend }
        #expect(window.display.subscription && window.display.provider == "Claude Code")
        root.composer.editor.insertText("Review the notes", replacementRange: .init(location: 0, length: 0))
        root.composer.send()
        try await decide(window, root, "t", allow: false, matching: ["claude", "denied.txt"])
        try await decide(window, root, "t", allow: true, matching: ["notes.txt", "draft", "reviewed"])
        try await decide(window, root, "t", allow: true, matching: ["temporary offline copy", "cat notes.txt"])
        try await eventually("Read the scripted Claude reply in the same thread") {
            window.display.canSend && window.snapshot.transcripts["t"]?.items.last?.text == "Review complete"
        }
        #expect(await server.decisions == ["deny", "allowOnce", "allowOnce"])
        #expect(window.display.selected == "t" && window.access.scope.accountID == "a")
        await window.feed.close()
    }

    @Test func changedLoginCannotAnswerAnExistingSubscriptionApproval() async throws {
        let directory = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let server = ClaudeProjectScript()
        let access = try await server.workspace(root: directory)
        let draft = SavedDraft(text: "Review the notes", access: .edit, requestID: "once")
        let receipt = try await access.submit(access.prepare(draft, threadID: nil))
        let page = try await access.api.readTranscript(id: receipt.threadID)
        let shown = access.review(page.thread, pending: page.pending)
        try #require(shown.canDecide)
        await server.changeBinding()
        await #expect(throws: ServiceFailure.denied) {
            try await access.decide(.deny, shown: shown)
        }
        #expect(await server.decisions.isEmpty)
    }

    private func connect(_ app: LiveApplication, _ fixture: ProviderFixture) async throws -> LocalSetupForm {
        let provider = fixture.selection.provider
        app.detectProviders = { [provider: fixture.selection.executable] }
        app.presentSetup(restoring: true)
        try await eventually("First run should offer a choice of account") { app.panel != nil }
        let form = try #require(app.panel?.form)
        form.modes.selectedSegment = 1
        form.modes.sendAction(form.modes.action, to: form.modes.target)
        form.providers.selectedSegment = provider == .codex ? 0 : 1
        form.providers.sendAction(form.providers.action, to: form.providers.target)
        form.send(.project(fixture.selection.project))
        #expect(!form.connect.isEnabled && form.accounts.isHidden)
        form.trust.performClick(nil)
        form.allow.performClick(nil)
        try #require(form.connect.isEnabled)
        form.connect.performClick(nil)
        try await eventually("Connect with the selected subscription") { app.opening == nil }
        return form
    }

    private func exerciseProject(worktree: Bool) async throws {
        let fixture = try ProviderFixture()
        let provider = fixture.selection.provider
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try fixture.trackMarker()
        try Data("{}".utf8).write(to: fixture.login)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: fixture.login.path)
        let saved = try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            let form = try await connect(app, fixture)
            try #require(
                form.status.stringValue.isEmpty || app.panel == nil, Comment(rawValue: form.status.stringValue))
            let window = try #require(app.windows.values.first)
            try await eventually("Project Coding should be ready") { window.display.canSend }
            let account = try #require(window.access.scope.accountID)
            #expect(window.access.mode == .subscriptionProject)
            #expect(window.access.grant.scopes == ["read", "run", "approve"])
            #expect(window.display.coding && window.display.fresh.edit && window.display.subscription)
            let root = try #require(window.surface.window.contentView as? Content)
            if worktree { root.model.perform(.location(.worktree)) }
            root.model.perform(.access(.readOnly))
            #expect(root.model.draft.location == (worktree ? .worktree : .local))
            #expect(root.model.draft.access == .ask)
            #expect(window.drafts.value.fresh.input.worktree == worktree && window.drafts.value.fresh.input.edit)
            root.composer.editor.insertText("Edit the marker", replacementRange: .init(location: 0, length: 0))
            root.composer.send()
            try await eventually("A new coding thread should open") { window.display.selected != nil }
            let id = try #require(window.display.selected)
            try await eventually("Wait for a project approval or terminal status") {
                guard let thread = window.snapshot.transcripts[id]?.thread else { return false }
                return thread.knownStatus == .waiting || thread.knownStatus == .failed
            }
            let row = try #require(window.snapshot.transcripts[id]?.thread)
            #expect(row.accountID == account && row.access == "edit" && row.agent == provider.rawValue)
            #expect(row.location.kind == (worktree ? "newWorktree" : "local"))
            let checkout = URL(filePath: try #require(row.path)).resolvingSymlinksInPath()
            try #require(checkout.path.hasPrefix(fixture.root.resolvingSymlinksInPath().path + "/"))
            let marker = checkout.appending(path: "fixture.txt")
            #expect(
                (marker.resolvingSymlinksInPath().path != fixture.marker.resolvingSymlinksInPath().path)
                    == worktree)
            try await decide(window, root, id, allow: false, matching: ["denied.txt", "decline me"])
            try await decide(window, root, id, allow: true, matching: ["fixture.txt", "before", "after"])
            try await decide(
                window, root, id, allow: true,
                matching: ["temporary offline copy", "won’t be written back", "grep -qx after", "TEST_OK"])
            try await eventually("Read the final answer and the reviewed edit") {
                window.snapshot.transcripts[id]?.thread.knownStatus == .completed && window.display.canSend
                    && window.display.threads.first?.files.first?.patch.contains("+after") == true
            }
            let page = try await window.access.api.readTranscript(id: id)
            #expect(page.items.contains { $0.text.contains("FIXTURE_DONE") })
            #expect(!FileManager.default.fileExists(atPath: checkout.appending(path: "denied.txt").path))
            #expect(try String(contentsOf: marker, encoding: .utf8) == "after\n")
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == (worktree ? "before\n" : "after\n"))
            root.toggleChanges()
            #expect(root.changes.displayedPatch.contains("+after"))
            root.toggleChanges()
            root.composer.editor.insertText("follow up", replacementRange: .init(location: 0, length: 0))
            let old = window.feed
            window.handle(.recover(.reconnect))
            try await eventually("Recheck the authorized scope and keep the draft") {
                app.reconnecting.isEmpty && window.feed !== old && window.display.canSend
            }
            #expect(window.surface.input == "follow up" && window.display.selected == id)
            #expect(await app.safety.saveForQuit([window]) == nil)
            return (window.id, id, account, checkout)
        }
        try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.presentSetup(restoring: true)
            try await eventually("Restore project access on a new instance") { app.opening == nil }
            let window = try #require(app.windows[saved.0])
            let id = saved.1
            try await eventually("Restore the original project thread and unsent draft") {
                window.display.selected == id && window.surface.input == "follow up" && window.display.canSend
            }
            #expect(window.access.scope.accountID == saved.2 && window.access.mode == .subscriptionProject)
            let root = try #require(window.surface.window.contentView as? Content)
            root.composer.send()
            try await eventually("Use the same checkout for the follow-up") {
                window.snapshot.transcripts[id]?.items.last?.text.contains("FOLLOW_OK") == true
                    && window.display.canSend
            }
            #expect(try await window.access.api.readTranscript(id: id).turns.count == 2)
            root.composer.editor.insertText("pending", replacementRange: .init(location: 0, length: 0))
            root.composer.send()
            try await eventually("The final proposal can be stopped") {
                window.display.canDecide && window.display.canStop
            }
            root.model.perform(.stop)
            try await eventually("Wait for cancellation from the helper") {
                window.snapshot.transcripts[id]?.thread.knownStatus == .cancelled && window.display.canSend
            }
            #expect(!FileManager.default.fileExists(atPath: saved.3.appending(path: "pending.txt").path))
        }
    }

    private func decide(
        _ window: LiveWindow, _ root: Content, _ id: String, allow: Bool, matching parts: [String]
    ) async throws {
        try await eventually("Wait for \(parts[0]) in the approval footer") {
            window.display.canDecide && !window.busy && window.snapshot.transcripts[id]?.pending.count == 1
        }
        let shown = try #require(window.snapshot.transcripts[id]?.pending.first?.approvalID)
        var confirmed = false
        window.confirm = { _, details, approving, reply in
            confirmed = approving == allow && parts.allSatisfy { details.contains($0) }
            reply(confirmed)
        }
        let footer = root.transcript.footer
        let button = allow ? footer.primary : footer.secondary
        try #require(button.isEnabled && !button.isHiddenOrHasHiddenAncestor)
        button.performClick(nil)
        try #require(confirmed)
        try await eventually("Wait for the server to acknowledge the decision for \(parts[0])") {
            window.snapshot.transcripts[id]?.pending.first?.approvalID != shown
                || (!window.busy && window.display.notice != nil)
        }
        try #require(
            window.snapshot.transcripts[id]?.pending.first?.approvalID != shown,
            Comment(rawValue: "Decision for \(parts[0]): \(window.display.notice ?? "unknown result")"))
    }
}
