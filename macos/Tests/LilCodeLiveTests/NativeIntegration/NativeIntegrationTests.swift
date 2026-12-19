import Foundation
import LilCodeSDK
import Testing

@testable import LilCodeLive

/// Set LIL_CODE_TEST_HELPER to an absolute path to a local Rust debug helper.
/// The provider is always the inert native executable built from CodexFixture.
@Suite(.enabled(if: ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"] != nil), .serialized)
struct NativeIntegrationTests {
    @Test func subscriptionRequiresSignInAndResumesTheOriginalThread() async throws {
        let fixture = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: fixture.root) }
        let setup = fixture.setup
        let first = try await fixture.foreground { service in
            await #expect(throws: LocalSetupError.signInRequired(.codex)) {
                try await setup.connect(fixture.selection, using: service, trustingProject: true)
            }
            #expect(try setup.saved() == nil)
            // Rust checks that a private, regular login file exists. Only
            // our fixture answers account/read, without reading this file.
            try Data("{}".utf8).write(to: fixture.login)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: fixture.login.path)
            let workspace = try await setup.connect(fixture.selection, using: service, trustingProject: true)
            let api = try await checkedClient(workspace)
            let denied = try api.prepareThreadStart(
                projectID: workspace.projectID, prompt: "Scoped request", agent: "codex",
                accountID: workspace.accountID)
            do {
                _ = try await denied.send()
                Issue.record("Issued grants cannot use a local subscription")
            } catch LilCodeAPI.Failure.server(403, "forbidden", _) {}

            let request = try api.prepareThreadStart(
                projectID: workspace.projectID, prompt: "First message", agent: "codex",
                accountID: workspace.accountID)
            let receipt = try await sendNative(request, workspace: workspace, service: service)
            #expect(try await sendNative(request, workspace: workspace, service: service) == receipt)
            let page = try await completed(receipt, workspace: workspace, api: api)
            #expect(page.thread.access == "read")
            #expect(page.items.map(\.text) == ["First message", "Native started"])
            return (workspace, receipt)
        }

        try await fixture.foreground { service in
            let saved = try #require(try setup.saved())
            let workspace = try await setup.connect(saved, using: service, trustingProject: false)
            checkReopen(previous: first.0, current: workspace)
            let api = try await checkedClient(workspace)
            let page = try await completed(first.1, workspace: workspace, api: api)
            #expect(page.turns.map(\.turnID) == [first.1.turnID])
            let request = try api.prepareTurnStart(threadID: first.1.threadID, prompt: "Second message")
            let next = try await sendNative(request, workspace: workspace, service: service)
            #expect(next.threadID == first.1.threadID && next.turnID != first.1.turnID)
            let resumed = try await completed(next, workspace: workspace, api: api)
            #expect(resumed.turns.map(\.turnID) == [first.1.turnID, next.turnID])
            #expect(
                resumed.items.map(\.text) == [
                    "First message", "Native started", "Second message", "Native resumed",
                ])
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "before\n")

            try FileManager.default.removeItem(at: fixture.login)
            await #expect(throws: LocalSetupError.signInRequired(.codex)) {
                try await setup.connect(saved, using: service, trustingProject: false)
            }
        }
    }

    @Test func managedServerEditsOnlyWithAnExplicitCodingAccount() async throws {
        let fixture = try ProviderFixture()
        let setup = fixture.setup
        let first = try await fixture.managed { service, id in
            try fixture.trackMarker()
            #expect(try await setup.keyAccounts(using: service).isEmpty)
            try await fixture.seedCodingAccount(instanceID: id)
            let accounts = try await setup.keyAccounts(using: service)
            try #require(accounts.count == 1 && accounts[0].name == "Fixture")
            let selection = LocalSelection(
                provider: .codex, executable: fixture.selection.executable, project: fixture.selection.project,
                keyAccountID: accounts[0].id)
            let workspace = try await setup.connect(selection, using: service, trustingProject: true)
            #expect(workspace.accountID == accounts[0].id)
            let api = try await checkedClient(workspace)
            let request = try api.prepareThreadStart(
                projectID: workspace.projectID, prompt: "Edit marker", agent: "codex",
                accountID: workspace.accountID, access: .edit)
            let receipt = try await request.send()
            let page = try await completed(receipt, workspace: workspace, api: api)
            #expect(page.thread.access == "edit")
            #expect(page.items.map(\.text) == ["Edit marker", "Project edited"])
            #expect(try String(contentsOf: fixture.marker, encoding: .utf8) == "after\n")
            return (workspace, receipt)
        }
        try await fixture.managed { service, _ in
            let saved = try #require(try setup.saved())
            #expect(saved.keyAccountID == first.0.accountID)
            let workspace = try await setup.connect(saved, using: service, trustingProject: false)
            checkReopen(previous: first.0, current: workspace)
            let api = try await checkedClient(workspace)
            let page = try await completed(first.1, workspace: workspace, api: api)
            #expect(page.items.last?.text == "Project edited")
            let review = try await api.changesDiff(threadID: first.1.threadID, turnID: first.1.turnID)
            try #require(review.available && !review.omitted && review.preexisting.isEmpty)
            try #require(review.files.count == 1)
            let change = review.files[0]
            #expect(change.path == "fixture.txt" && change.status == "modified" && !change.truncated)
            #expect(change.patch.contains("-before") && change.patch.contains("+after"))
        }
        try FileManager.default.removeItem(at: fixture.root)
    }

    private func checkedClient(_ workspace: LocalWorkspace) async throws -> LilCodeAPI {
        let session = workspace.session
        let api = try LilCodeAPI(loopback: session.endpoint.url, token: session.token)
        let grant = try await api.currentClient()
        try #require(grant.clientID == session.clientID && grant.clientID != "owner")
        try #require(grant.projectID == workspace.projectID && grant.accountID == workspace.accountID)
        let scopes: Set<String> =
            workspace.selection.keyAccountID == nil ? ["read", "run"] : ["read", "run", "approve"]
        try #require(grant.scopes == scopes)
        let projects = try await api.listProjects()
        try #require(projects.count == 1 && projects[0].projectID == workspace.projectID && projects[0].trusted)
        return api
    }

    private func sendNative(
        _ request: LilCodeAPI.PreparedMutation<LilCodeAPI.Receipt>, workspace: LocalWorkspace,
        service: LocalService
    ) async throws -> LilCodeAPI.Receipt {
        let instance = try #require(workspace.session.endpoint.instanceID)
        return try await request.sendNative { method, body in
            try await service.nativeStart(
                method: method, body: body, instanceID: instance, projectID: workspace.projectID,
                accountID: workspace.accountID, agent: workspace.selection.provider.rawValue)
        }
    }

    private func checkReopen(previous: LocalWorkspace, current: LocalWorkspace) {
        #expect(previous.session.endpoint.instanceID != current.session.endpoint.instanceID)
        #expect(previous.session.endpoint.deviceID == current.session.endpoint.deviceID)
        #expect(previous.projectID == current.projectID && previous.accountID == current.accountID)
        #expect(previous.session.clientID == current.session.clientID)
    }

    private func completed(_ receipt: LilCodeAPI.Receipt, workspace: LocalWorkspace, api: LilCodeAPI) async throws
        -> LilCodeAPI.Transcript
    {
        let deadline = ContinuousClock.now + .seconds(20)
        repeat {
            let page = try await api.readTranscript(id: receipt.threadID)
            try #require(page.thread.threadID == receipt.threadID && page.thread.turnID == receipt.turnID)
            try #require(page.thread.projectID == workspace.projectID)
            try #require(page.thread.ownerID == workspace.session.endpoint.deviceID)
            try #require(page.thread.agent == "codex" && page.thread.accountID == workspace.accountID)
            if page.thread.knownStatus == .completed { return page }
            try #require(
                page.thread.knownStatus == .running, "Unexpected turn result: \(page.turns.last?.error ?? "")")
            try await Task.sleep(for: .milliseconds(30))
        } while ContinuousClock.now < deadline
        throw ServiceFailure.unavailable
    }
}
