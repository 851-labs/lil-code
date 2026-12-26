import Foundation
import MisoClient
import MisoSDK
import Testing

@testable import MisoLive

/// Set MISO_TEST_HELPER to an absolute path to a local Rust debug helper.
/// The provider is always the inert native executable built from CodexFixture.
@Suite(.enabled(if: RustWorkspace.enabled), .serialized)
struct NativeIntegrationTests {
    @Test func twoLiveChatsKeepTheirOwnSessionAndContinuedTurn() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try fixture.signIn()
        try await fixture.foreground { service in
            let account = try await fixture.setup.connect(fixture.selection, using: service)
            let access = try await checkedAccess(account, using: service)
            let a = try await access.submit(prepare("One", in: access))
            _ = try await waitFor(a, in: access)
            let b = try await access.submit(prepare("Two", in: access))
            _ = try await waitFor(b, in: access)
            #expect(a.threadID != b.threadID)
            for (first, original) in [(a, "One"), (b, "Two")] {
                let next = try await access.submit(prepare("Continue", in: access, after: first))
                let result = try await waitFor(next, in: access)
                #expect(result.thread.threadID == first.threadID && next.turnID != first.turnID)
                #expect(
                    result.entries.map(\.messageText) == [
                        original, "Native started", "Continue", "Native continued",
                    ])
            }
        }
    }

    @Test func subscriptionRequiresSignInAndResumesTheOriginalThread() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let setup = fixture.setup
        let first = try await fixture.foreground { service in
            await #expect(throws: LocalSetupError.signInRequired(.codex)) {
                try await setup.connect(fixture.selection, using: service)
            }
            #expect(try setup.saved() == nil)
            #expect(try setup.savedProjects().isEmpty)
            try fixture.signIn()
            let workspace = try await setup.connect(fixture.selection, using: service)
            let access = try await checkedAccess(workspace, using: service)
            #expect(workspace.projectID == nil && workspace.projectURL == nil)
            #expect(try setup.savedAccounts().map(\.id) == [workspace.accountID])

            let denied = try access.api.prepareThreadStart(
                accountID: workspace.accountID, prompt: "Scoped request")
            do {
                _ = try await denied.send()
                Issue.record("Issued grants cannot use a local subscription")
            } catch MisoAPI.Failure.server(403, "forbidden", _) {}

            let request = try prepare("First message", in: access)
            let receipt = try await access.submit(request)
            #expect(try await access.submit(request) == receipt)
            let page = try await waitFor(receipt, in: access)
            #expect(page.thread.access == "none" && page.thread.path == nil)
            #expect(page.entries.map(\.messageText) == ["First message", "Native started"])
            return (workspace, receipt)
        }

        try await fixture.foreground { service in
            let saved = try #require(try setup.saved())
            let workspace = try await setup.connect(saved, using: service, restoring: true)
            checkReopen(previous: first.0, current: workspace)
            let access = try await checkedAccess(workspace, using: service)
            let page = try await waitFor(first.1, in: access)
            #expect(page.turns.map(\.turnID) == [first.1.turnID])
            let request = try prepare("Second message", in: access, after: first.1)
            let next = try await access.submit(request)
            #expect(next.threadID == first.1.threadID && next.turnID != first.1.turnID)
            let resumed = try await waitFor(next, in: access)
            #expect(resumed.turns.map(\.turnID) == [first.1.turnID, next.turnID])
            #expect(resumed.turns.map(\.access) == ["none", "none"])
            #expect(
                resumed.entries.map(\.messageText) == [
                    "First message", "Native started", "Second message", "Native resumed",
                ])

            try FileManager.default.removeItem(at: fixture.login)
            await #expect(throws: LocalSetupError.signInRequired(.codex)) {
                try await setup.connect(saved, using: service, restoring: true)
            }
            // A missing login must not lose the existing account or silently
            // replace it with another billing source on recovery.
            try fixture.signIn()
            let recovered = try await setup.connect(saved, using: service, restoring: true)
            #expect(recovered.accountID == workspace.accountID && recovered.projectID == nil)
            #expect(try setup.savedAccounts().map(\.id) == [workspace.accountID])
            #expect(try setup.savedProjects().isEmpty)
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "before\n")
        }
    }

    @Test func subscriptionChangesAccessOnlyForTheSelectedProject() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        try fixture.signIn()
        try fixture.trackMarker()
        let setup = fixture.setup
        try await fixture.foreground { service in
            let account = try await setup.connect(fixture.selection, using: service)
            await #expect(throws: LocalSetupError.trustRequired) {
                try await setup.connect(account.selection, using: service, restoring: true, projectID: "unknown")
            }
            let first = try await setup.register(fixture.project, using: service)
            let other = try await setup.register(fixture.secondProject, using: service)
            try #require(first.id != other.id)
            #expect(Set(try setup.savedProjects().map(\.id)) == [first.id, other.id])
            let selected = try await setup.connect(
                account.selection, using: service, restoring: true, projectID: first.id)
            let access = try await checkedAccess(selected, using: service)
            #expect(selected.accountID == account.accountID && selected.projectURL == first.url)
            let initial = try await access.submit(prepare("Start with no access", in: access))
            let page = try await waitFor(initial, in: access)
            #expect(page.thread.access == "none" && page.thread.path == nil)
            #expect(page.entries.map(\.messageText) == ["Start with no access", "Native started"])

            let stale = try prepare("Stale edit", in: access, after: initial, permission: .edit)
            let read = try prepare("Read first marker", in: access, after: initial, permission: .read)
            let inspected = try await access.submit(read)
            let result = try await waitFor(inspected, in: access)
            #expect(result.thread.access == "read" && result.thread.path == first.url.path)
            #expect(result.entries.last?.replyText?.contains("READ_OK") == true)
            #expect(result.pending.isEmpty)
            await #expect(throws: MisoAPI.Failure.server(status: 409, code: "stale_turn", message: nil)) {
                try await access.submit(stale)
            }
            let switched = try await setup.connect(
                account.selection, using: service, restoring: true, projectID: other.id)
            let alternate = try await checkedAccess(switched, using: service)
            #expect(switched.accountID == account.accountID && switched.projectURL == other.url)
            #expect(switched.session.clientID != selected.session.clientID)
            #expect(!alternate.permits(result.thread))
            try await requireHidden(inspected, from: alternate)
            let crossProject = try prepare("Wrong folder", in: alternate, after: inspected, permission: .edit)
            await #expect(throws: ServiceFailure.denied) { try await alternate.submit(crossProject) }
            let second = try await alternate.submit(
                prepare("Read second marker", in: alternate, permission: .read))
            let secondPage = try await waitFor(second, in: alternate)
            #expect(secondPage.thread.path == other.url.path)
            #expect(secondPage.entries.last?.replyText?.contains("SECOND_OK") == true)

            let restored = try await setup.connect(
                account.selection, using: service, restoring: true, projectID: first.id)
            #expect(restored.session.clientID == selected.session.clientID)
            let original = try await checkedAccess(restored, using: service)
            let edit = try await approveEdit(in: original, fixture: fixture, after: inspected)
            let off = try await original.submit(prepare("No further access", in: original, after: edit))
            _ = try await waitFor(off, in: original)
            // Reconciliation of an earlier successful read must return its
            // existing receipt without restoring the now-withdrawn permission.
            #expect(try await original.submit(read) == inspected)
            let final = try await waitFor(off, in: original)
            #expect(final.turns.map(\.access) == ["none", "read", "edit", "none"])
            #expect(final.thread.path == nil && final.pending.isEmpty)
            #expect(
                final.entries.filter { $0.turnID == off.turnID }.map(\.messageText) == [
                    "No further access", "Native started",
                ])
            #expect(try String(contentsOf: fixture.secondMarker, encoding: .utf8) == "second\n")
            // A replacement directory at the same path has not been trusted.
            try FileManager.default.moveItem(
                at: fixture.secondProject, to: fixture.root.appending(path: "original"))
            try FileManager.default.createDirectory(at: fixture.secondProject, withIntermediateDirectories: false)
            let replaced = try prepare("Never read a replacement", in: alternate, permission: .read)
            await #expect(throws: LocalSetupError.trustRequired) {
                try await alternate.submit(replaced)
            }
            await #expect(throws: LocalSetupError.trustRequired) {
                try await setup.connect(account.selection, using: service, restoring: true, projectID: other.id)
            }
            let detached = try await setup.connect(account.selection, using: service, restoring: true)
            let noProject = try await checkedAccess(detached, using: service)
            try await requireHidden(off, from: noProject)
            #expect(detached.projectID == nil && detached.projectURL == nil)
            #expect(detached.session.clientID == account.session.clientID)
            #expect(try setup.savedAccounts().map(\.id) == [account.accountID])
        }
    }

    @Test func managedServerEditsOnlyWithAnExplicitAPIAccount() async throws {
        let fixture = try ProviderFixture()
        let setup = fixture.setup
        let first = try await fixture.managed { service, _ in
            try fixture.trackMarker()
            #expect(try await setup.keyAccounts(for: .codex, using: service).isEmpty)
            let destination = try await service.prepareKeyAccount(for: .codex)
            let key = Data("inert-test-value".utf8)
            let account = try await service.addKeyAccount(destination, key: key)
            #expect(try await setup.keyAccounts(for: .codex, using: service) == [account])
            let selection = LocalSelection(
                provider: .codex, executable: fixture.selection.executable, keyAccountID: account.id)
            let connected = try await setup.connect(selection, using: service)
            #expect(connected.accountID == account.id && connected.projectID == nil)
            let empty = try await checkedAccess(connected, using: service)
            let chat = try await empty.submit(prepare("No project", in: empty))
            let reply = try await waitFor(chat, in: empty)
            #expect(reply.thread.access == "none" && reply.thread.path == nil)
            #expect(reply.entries.map(\.messageText) == ["No project", "API started"])
            // Switching between two saved accounts on the same provider
            // must also switch the client grant, even without a folder.
            let another = try await service.prepareKeyAccount(for: .codex)
            let second = try await service.addKeyAccount(another, key: key)
            let alternate = LocalSelection(
                provider: .codex, executable: fixture.selection.executable, keyAccountID: second.id)
            let switched = try await setup.connect(alternate, using: service)
            let other = try await checkedAccess(switched, using: service)
            try #require(
                other.scope.accountID != empty.scope.accountID && other.grant.clientID != empty.grant.clientID)
            try await requireHidden(chat, from: other)
            let wrong = try prepare("Wrong account", in: other, after: chat)
            await #expect(throws: ServiceFailure.denied) { try await other.submit(wrong) }

            let project = try await setup.register(fixture.project, using: service)
            let workspace = try await setup.connect(
                selection, using: service, restoring: true, projectID: project.id)
            let access = try await checkedAccess(workspace, using: service)
            #expect(try setup.savedAccounts().map(\.id) == [account.id, second.id])
            #expect(workspace.accountID == account.id && !workspace.selection.isSubscription)
            try await requireHidden(chat, from: access)
            let receipt = try await approveEdit(in: access, fixture: fixture)
            let settings = try Data(contentsOf: setup.settingsURL)
            #expect(settings.range(of: key) == nil)
            return (workspace, receipt)
        }
        try await fixture.managed { service, _ in
            let saved = try #require(try setup.saved())
            #expect(saved.keyAccountID == first.0.accountID)
            let workspace = try await setup.connect(
                saved, using: service, restoring: true, projectID: first.0.projectID)
            checkReopen(previous: first.0, current: workspace)
            let access = try await checkedAccess(workspace, using: service)
            let page = try await waitFor(first.1, in: access)
            #expect(page.entries.last?.replyText?.contains("Project edited") == true)
            let review = try await access.api.changesDiff(threadID: first.1.threadID, turnID: first.1.turnID)
            try #require(review.available && !review.omitted && review.preexisting.isEmpty)
            try #require(review.files.count == 1)
            let change = review.files[0]
            #expect(change.path == "fixture.txt" && change.status == "modified" && !change.truncated)
            #expect(change.patch.contains("-before") && change.patch.contains("+after"))
        }
        try FileManager.default.removeItem(at: fixture.root)
    }

    private func checkedAccess(_ workspace: LocalWorkspace, using service: LocalService) async throws
        -> WorkspaceAccess
    {
        let access = try await WorkspaceAccess.connect(workspace, service: service)
        let grant = access.grant
        try #require(grant.clientID == workspace.session.clientID && grant.clientID != "owner")
        try #require(grant.projectID == workspace.projectID && grant.accountID == workspace.accountID)
        let scopes: Set<String> = workspace.projectID == nil ? ["read", "run"] : ["read", "run", "approve"]
        try #require(grant.scopes == scopes)
        let projects = try await access.api.listProjects()
        if let projectID = workspace.projectID {
            try #require(projects.count == 1 && projects[0].projectID == projectID && projects[0].trusted)
        } else {
            try #require(projects.isEmpty && !access.hasApproval)
            for permission in [SavedDraft.Access.read, .edit] {
                #expect(throws: ServiceFailure.denied) {
                    try prepare("No folder", in: access, permission: permission)
                }
            }
        }
        return access
    }

    private func requireHidden(_ head: MisoAPI.Receipt, from access: WorkspaceAccess) async throws {
        do {
            _ = try await access.api.readTranscript(id: head.threadID)
            Issue.record("An unrelated workspace could read this conversation")
        } catch MisoAPI.Failure.server(403, "forbidden", _) {}
    }

    private func prepare(
        _ text: String, in access: WorkspaceAccess, after head: MisoAPI.Receipt? = nil,
        permission: SavedDraft.Access = .none
    ) throws -> MisoAPI.PreparedMutation<MisoAPI.Receipt> {
        let draft = SavedDraft(
            text: text, access: permission, requestID: UUID().uuidString, expectedHeadTurnID: head?.turnID)
        return try access.prepare(draft, threadID: head?.threadID)
    }

    private func approveEdit(
        in access: WorkspaceAccess, fixture: ProviderFixture, after head: MisoAPI.Receipt? = nil
    ) async throws -> MisoAPI.Receipt {
        let edit = try prepare("Edit marker", in: access, after: head, permission: .edit)
        let receipt = try await access.submit(edit)
        do {
            let waiting = try await waitFor(receipt, in: access, status: .waiting)
            let shown = access.review(waiting.thread, turn: waiting.turns.last, pending: waiting.pending)
            try #require(shown.canDecide && shown.approval?.kind == "fileChange")
            let folder = try FileIdentity.project(fixture.project).path
            try #require(shown.approval?.cwd == folder && shown.details.contains(folder))
            let billing = access.isSubscription ? "Subscription" : "API key · billed separately"
            let required = ["fixture.txt", "before", "after", billing, "Ask before edits and commands"]
            try #require(required.allSatisfy { shown.details.contains($0) })
            try #require(try String(contentsOf: fixture.marker, encoding: .utf8) == "before\n")
            try await access.decide(.allowOnce, shown: shown)
            let page = try await waitFor(receipt, in: access)
            #expect(page.thread.access == "edit" && page.pending.isEmpty)
            #expect(page.entries.last?.replyText?.contains("Project edited") == true)
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "after\n")
            return receipt
        } catch {
            try? await access.api.prepareTurnCancel(threadID: receipt.threadID, turnID: receipt.turnID).send()
            throw error
        }
    }

    private func checkReopen(previous: LocalWorkspace, current: LocalWorkspace) {
        #expect(previous.session.endpoint.instanceID != current.session.endpoint.instanceID)
        #expect(previous.session.endpoint.deviceID == current.session.endpoint.deviceID)
        #expect(previous.projectID == current.projectID && previous.accountID == current.accountID)
        #expect(previous.session.clientID == current.session.clientID)
    }

    private func waitFor(
        _ receipt: MisoAPI.Receipt, in access: WorkspaceAccess,
        status: MisoAPI.ThreadSummary.Status = .completed
    ) async throws -> MisoAPI.Transcript {
        let deadline = ContinuousClock.now + .seconds(20)
        repeat {
            let page = try await access.api.readTranscript(id: receipt.threadID)
            try #require(page.thread.threadID == receipt.threadID && page.thread.turnID == receipt.turnID)
            try #require(page.thread.projectID == access.scope.projectID)
            try #require(page.thread.ownerID == access.scope.deviceID)
            try #require(page.thread.agent == "codex" && page.thread.accountID == access.scope.accountID)
            try #require(page.thread.access == page.turns.last?.access)
            if page.thread.knownStatus == status { return page }
            try #require(
                page.thread.knownStatus == .running, "Unexpected turn result: \(page.turns.last?.error ?? "")")
            try await Task.sleep(for: .milliseconds(30))
        } while ContinuousClock.now < deadline
        throw ServiceFailure.unavailable
    }
}
