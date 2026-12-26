import AppKit
import DependenciesTestSupport
import Testing

@testable import MisoClient
@testable import MisoLive

/// The bundled-helper cases use a foreground Rust server and fixture CLI.
/// A separate in-memory Claude peer exercises the positive UI path without
/// touching Keychain or relaxing the host's code-signature requirement.
@MainActor
@Suite(.serialized, .dependencies(workspaceDependencies))
struct SubscriptionProjectTests {
    @Test(.enabled(if: RustWorkspace.enabled)) func codexChatGPTTrustedProjectWithBundledHelper() async throws {
        try await exerciseProject(worktree: false)
    }

    @Test(.enabled(if: RustWorkspace.enabled)) func codexChatGPTNewWorktreeWithBundledHelper() async throws {
        try await exerciseProject(worktree: true)
    }

    // A refused native login is a required result on macOS. The separate
    // scripted-server test covers a successful flow without a personal login.
    @Test(.enabled(if: RustWorkspace.enabled)) func claudeCodeTrustedProjectWithBundledHelper() async throws {
        let fixture = try ProviderFixture(provider: .claude)
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            let form = try await connect(app, fixture)
            #expect(app.windows.isEmpty && app.panel?.window.contentView === form)
            #expect(!form.connect.isEnabled && form.executable.check.isEnabled)
            #expect(form.status.stringValue.contains("signed native Claude Code"))
            #expect(try fixture.setup.saved() == nil)
            #expect(try fixture.setup.savedProjects().isEmpty)
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "before\n")

            // The offline probe succeeded. The login probe is the one that
            // failed, rather than the file being missing or malformed.
            let endpoint = try await service.ensure()
            let instance = try #require(endpoint.instanceID)
            let owner = SetupOwner(service: service, instanceID: instance)
            let account = try await owner.account(for: fixture.selection, savedID: nil, restoring: false)
            let input = try JSONEncoder().encode(["agent": "claude", "accountId": account.id])
            let data = try await service.ownerCall("agent.inspect", body: input, instanceID: instance)
            let report = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
            #expect(report["version"] as? String == "2.1.99")
            #expect(report["available"] as? Bool == true && report["ready"] as? Bool == false)
            #expect(report["status"] as? String == "invalidExecutable")
        }
    }

    @Test func claudeCodeTrustedProjectWithScriptedServer() async throws {
        _ = NSApplication.shared
        let directory = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let server = ClaudeProjectScript()
        let access = try await server.workspace(root: directory)
        let window = LiveWindow(
            access: access, feed: access.feed(), store: DraftStore(directory: directory.appending(path: "drafts")),
            saved: SavedWindow())
        defer {
            window.disconnect()
            window.surface.window.close()
        }
        let root = try #require(window.surface.window.contentView as? Content)
        try await eventually("Scripted project should be ready") { window.display.canSend }
        #expect(window.display.subscription && window.display.provider == "Claude Code")
        try chooseAccess(.ask, in: root)
        root.composer.editor.insertText("Review the notes", replacementRange: .init(location: 0, length: 0))
        root.composer.send()
        try await decide(window, root, "t", allow: false, matching: ["claude", "denied.txt"])
        try await decide(window, root, "t", allow: true, matching: ["notes.txt", "draft", "reviewed"])
        try await decide(window, root, "t", allow: true, matching: ["temporary offline copy", "cat notes.txt"])
        try await eventually("Read the scripted Claude reply in the same thread") {
            window.display.canSend
                && window.snapshot.transcripts["t"]?.entries.last?.replyText == "Review complete"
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
        let shown = access.review(page.thread, turn: page.turns.last, pending: page.pending)
        try #require(shown.canDecide)
        await server.changeBinding()
        await #expect(throws: ServiceFailure.denied) {
            try await access.decide(.deny, shown: shown)
        }
        #expect(await server.decisions.isEmpty)
    }

    private func connect(_ app: LiveApplication, _ fixture: ProviderFixture) async throws -> AccountSetupForm {
        let provider = fixture.selection.provider
        app.detectProviders = { [provider: fixture.selection.executable] }
        app.presentSetup(restoring: true)
        try await eventually("First run should offer Get Started") { app.panel?.showsWelcome == true }
        app.panel?.welcome.start.performClick(nil)
        let editor = try #require(app.draftWindows.values.first)
        editor.surface.onIntent(.addAccount)
        try await eventually("Open Accounts without another editor") { app.panel?.showsWelcome == false }
        let panel = try #require(app.panel)
        panel.form.send(.provider(provider))
        try #require(panel.form.connect.isEnabled)
        panel.form.connect.performClick(nil)
        try await eventually("Connect with the selected subscription") { app.opening == nil }
        return panel.form
    }

    private func chooseAccess(_ choice: Access, in root: Content) throws {
        let picker = root.composer.access
        try #require(!picker.isHidden && picker.isEnabled && root.model.draft.access == .none)
        try #require(picker.options.map(\.id) == Access.allCases.map(\.rawValue))
        picker.choose(choice.rawValue)
        try #require(picker.selectedID == choice.rawValue && root.model.draft.access == choice)
    }

    private func addProject(_ fixture: ProviderFixture, to window: LiveWindow, in app: LiveApplication)
        async throws -> String
    {
        let root = try #require(window.surface.window.contentView as? Content)
        try #require(window.access.scope.projectID == nil && window.access.grant.scopes == ["read", "run"])
        #expect(window.display.projects.isEmpty && root.composer.access.isHidden)
        root.model.perform(.access(.ask))
        #expect(root.model.draft.access == .none)
        root.composer.editor.insertText("No folder draft", replacementRange: .init(location: 0, length: 0))
        var pickerCount = 0
        app.chooseProject = { parent in
            #expect(parent === window.surface.window)
            pickerCount += 1
            return pickerCount == 1 ? nil : fixture.project
        }
        let projects = root.context.project
        try #require(projects.isEnabled)
        projects.choose("add")
        try await eventually("Cancelling the picker leaves the draft unchanged") {
            pickerCount == 1 && app.switching.isEmpty
        }
        #expect(window.access.scope.projectID == nil && window.surface.input == "No folder draft")
        #expect(try fixture.setup.savedProjects().isEmpty)
        try #require(projects.isEnabled)
        projects.choose("add")
        try await eventually("Open the chosen folder with the same account") {
            app.switching.isEmpty && window.access.scope.projectID != nil && window.display.canSend
        }
        #expect(pickerCount == 2 && window.surface.window.attachedSheet == nil)
        let project = try #require(window.access.scope.projectID)
        #expect(try fixture.setup.savedProjects().map(\.id) == [project])
        #expect(window.display.projects.map(\.id) == [project] && window.display.projectID == project)
        #expect(window.display.fresh.access == .none && window.surface.input == "No folder draft")
        #expect(root.model.draft.access == .none && window.display.subscription)
        #expect(window.surface.window.firstResponder === root.composer.editor)
        root.composer.editor.insertText(
            "", replacementRange: NSRange(location: 0, length: "No folder draft".utf16.count))
        #expect(try await window.access.api.listThreads(projectID: project).isEmpty)
        return project
    }

    private func exerciseProject(worktree: Bool) async throws {
        let fixture = try ProviderFixture()
        let provider = fixture.selection.provider
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try fixture.trackMarker()
        try fixture.signIn()
        let saved = try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            let form = try await connect(app, fixture)
            try #require(
                form.status.stringValue.isEmpty || app.panel == nil, Comment(rawValue: form.status.stringValue))
            let window = try #require(app.windows.values.first)
            try await eventually("The account can send without selecting a folder") { window.display.canSend }
            try #require(app.panel == nil)
            let account = window.access.scope.accountID
            let project = try await addProject(fixture, to: window, in: app)
            #expect(window.access.isSubscription && window.access.scope.accountID == account)
            #expect(window.access.grant.scopes == ["read", "run", "approve"])
            let root = try #require(window.surface.window.contentView as? Content)
            root.model.perform(.location(.worktree))
            #expect(root.model.draft.location == .local)
            try chooseAccess(.ask, in: root)
            if worktree {
                let location = root.context.location
                try #require(!location.isHidden && location.isEnabled)
                location.choose(Location.worktree.rawValue)
            }
            #expect(root.model.draft.location == (worktree ? .worktree : .local))
            #expect(root.model.draft.access == .ask)
            #expect(
                window.drafts.value.fresh.input.worktree == worktree && window.drafts.value.fresh.access == .edit)
            root.composer.editor.insertText("Edit the marker", replacementRange: .init(location: 0, length: 0))
            root.composer.send()
            try await eventually("A new project conversation should open") { window.display.selected != nil }
            let id = try #require(window.display.selected)
            try await eventually("Wait for a project approval or terminal status") {
                guard let thread = window.snapshot.transcripts[id]?.thread else { return false }
                return thread.knownStatus == .waiting || thread.knownStatus == .failed
            }
            let row = try #require(window.snapshot.transcripts[id]?.thread)
            #expect(row.accountID == account && row.projectID == project)
            #expect(row.access == "edit" && row.agent == provider.rawValue)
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
            #expect(page.entries.contains { $0.replyText?.contains("FIXTURE_DONE") == true })
            #expect(!FileManager.default.fileExists(atPath: checkout.appending(path: "denied.txt").path))
            #expect(try String(contentsOf: marker, encoding: .utf8) == "after\n")
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == (worktree ? "before\n" : "after\n"))
            root.toggleChanges()
            #expect(root.changes?.displayedPatch.contains("+after") == true)
            root.toggleChanges()
            #expect(root.model.draft.access == .none)
            root.composer.editor.insertText("follow up", replacementRange: .init(location: 0, length: 0))
            let old = window.feed
            window.handle(.recover(.reconnect))
            try await eventually("Recheck the authorized scope and keep the draft") {
                app.reconnecting.isEmpty && window.feed !== old && window.display.canSend
            }
            #expect(window.surface.input == "follow up" && window.display.selected == id)
            root.startDraft()
            try await eventually("Start a separate draft outside this project") {
                app.switching.isEmpty && window.display.projectID == nil && window.display.canSend
            }
            #expect(root.composer.editor.string.isEmpty)
            root.composer.editor.insertText(
                "No folder draft", replacementRange: root.composer.editor.selectedRange())
            #expect(await app.safety.saveForQuit([window]) == nil)
            return (window: window.id, thread: id, account: account, checkout: checkout, project: project)
        }
        try await fixture.foreground { service in
            let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
            defer { app.closeHiddenWindows() }
            app.presentSetup(restoring: true)
            try await eventually("Restore the account on a new instance") { app.opening == nil }
            let window = try #require(app.windows[saved.window])
            let id = saved.thread
            try await eventually("Reopen the separate draft without a folder") {
                app.panel == nil && window.display.canSend && window.surface.input == "No folder draft"
            }
            #expect(window.access.scope.projectID == nil && window.display.selected == nil)
            #expect(
                window.display.projects.map(\.id) == [saved.project]
                    && window.display.threads.contains { $0.id == id })
            let root = try #require(window.surface.window.contentView as? Content)
            let row = try #require(
                root.sidebar.visibleThreads.first { root.model.connection?.serverID(for: $0) == id })
            root.sidebar.list.activate(.thread(row))
            try await eventually("Restore the original project thread and unsent draft") {
                app.switching.isEmpty && window.access.scope.projectID == saved.project
                    && window.display.selected == id && window.surface.input == "follow up"
                    && window.display.canSend
            }
            #expect(window.access.scope.accountID == saved.account && window.access.isSubscription)
            #expect(root.context.isHidden && root.sidebar.list.selectedID == .thread(row))
            try chooseAccess(.readOnly, in: root)
            root.composer.send()
            try await eventually("Use the same checkout for the follow-up") {
                window.snapshot.transcripts[id]?.entries.last?.replyText?.contains("FOLLOW_OK") == true
                    && window.display.canSend
            }
            let resumed = try await window.access.api.readTranscript(id: id)
            #expect(resumed.turns.map(\.access) == ["edit", "read"])
            let checkout = URL(filePath: try #require(resumed.thread.path)).resolvingSymlinksInPath()
            #expect(checkout.path == saved.checkout.path)

            // The local client can withdraw access while keeping the original
            // checkout for a later turn. The scoped API alone cannot do this.
            let location = worktree ? Location.worktree : .local
            #expect(root.model.draft.location == location && root.model.draft.access == .none)
            root.composer.editor.insertText("No further access", replacementRange: .init(location: 0, length: 0))
            root.composer.send()
            try await eventually("Finish the reply without project access") {
                window.display.canSend && window.snapshot.transcripts[id]?.turns.count == 3
            }
            let restricted = try await window.access.api.readTranscript(id: id)
            #expect(restricted.turns.map(\.access) == ["edit", "read", "none"])
            #expect(
                restricted.thread.path == nil && restricted.thread.location.kind == resumed.thread.location.kind)
            #expect(root.model.draft.location == location && root.model.draft.access == .none)
            try chooseAccess(.ask, in: root)
            root.composer.editor.insertText("pending", replacementRange: .init(location: 0, length: 0))
            root.composer.send()
            try await eventually("The final proposal can be stopped") {
                window.display.canDecide && window.display.canStop
            }
            root.model.perform(.stop)
            try await eventually("Wait for cancellation from the helper") {
                window.snapshot.transcripts[id]?.thread.knownStatus == .cancelled && window.display.canSend
            }
            #expect(!FileManager.default.fileExists(atPath: saved.checkout.appending(path: "pending.txt").path))
        }
    }

    private func decide(
        _ window: LiveWindow, _ root: Content, _ id: String, allow: Bool, matching parts: [String]
    ) async throws {
        try await eventually("Wait for \(parts[0]) in the approval footer") {
            window.display.canDecide && !window.busy && window.snapshot.transcripts[id]?.pending.count == 1
        }
        let shown = try #require(window.snapshot.transcripts[id]?.pending.first?.approvalID)
        let folder = try #require(window.snapshot.transcripts[id]?.thread.path)
        var confirmed = false
        window.confirm = { _, details, approving, reply in
            confirmed = approving == allow && details.contains(folder) && parts.allSatisfy { details.contains($0) }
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
