import Foundation
import Testing

@testable import LilCodeLive

struct ProjectAccessTests {
    @Test func checkTheSelectedCapabilityBeforeBindingAnAccountOrTrustingAFolder() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        for provider in LocalProvider.allCases {
            let other: LocalProvider = provider == .codex ? .claude : .codex
            let base = try fixture.selection(provider)
            let choice = LocalSelection(
                provider: provider, executable: base.executable, project: base.project, projectSubscription: true)
            for caps in [[], ["sse", other.projectCapability, "unknown"]] {
                let old = SetupPeer(choice, capabilities: caps)
                let endpoint = await old.ensure()
                await #expect(throws: LocalSetupError.projectsUnsupported(provider, endpoint)) {
                    try await fixture.setup.connect(choice, using: old, trustingProject: true)
                }
                #expect(await old.calls == ["server.hello"])
            }

            let expired = SetupPeer(
                choice, status: "reauthenticationRequired", credential: "localLogin",
                capabilities: [provider.projectCapability])
            await #expect(throws: LocalSetupError.signInRequired(provider)) {
                try await fixture.setup.connect(choice, using: expired, trustingProject: true)
            }
            #expect(await expired.calls == ["server.hello", "project.list", "account.list", "agent.inspect"])
            let ready = SetupPeer(choice, credential: "localLogin", capabilities: [provider.projectCapability])
            let workspace = try await fixture.setup.connect(choice, using: ready, trustingProject: true)
            #expect(workspace.accountID == "account-1" && workspace.selection.keyAccountID == nil)
            #expect(workspace.accountName == provider.loginTitle)
            #expect(try fixture.setup.saved() == choice)
            #expect(
                await ready.calls == [
                    "server.hello", "project.list", "account.list", "agent.inspect", "project.register", "session",
                ])
            let restore = SetupPeer(
                choice, credential: "localLogin", trusted: true, capabilities: [provider.projectCapability])
            _ = try await fixture.setup.connect(choice, using: restore, trustingProject: false)
            #expect(
                await restore.calls == [
                    "server.hello", "project.list", "account.list", "agent.inspect", "session",
                ])
            await #expect(throws: LocalSetupError.trustRequired) {
                try await fixture.setup.connect(base, using: restore, trustingProject: false)
            }
            let changed = SetupPeer(
                choice, credential: "localLogin", trusted: true, accountID: "changed",
                capabilities: [provider.projectCapability])
            await #expect(throws: LocalSetupError.accountChanged) {
                try await fixture.setup.connect(choice, using: changed, trustingProject: false)
            }
        }
    }

    @Test func chatAndProjectRequestsNeverInterchangeOnTheOwnerChannel() throws {
        let chat = NativeScope(projectID: "p", accountID: "a", agent: "codex")
        let project = NativeScope(projectID: "p", accountID: "a", agent: "codex", projectSubscription: true)
        func request(_ mode: String?, _ access: String, _ location: [String: String]) throws -> Data {
            var body: [String: Any] = [
                "projectId": "p", "accountId": "a", "agent": "codex", "access": access, "location": location,
                "prompt": "test", "requestId": "request",
            ]
            body["subscriptionMode"] = mode
            return try JSONSerialization.data(withJSONObject: body)
        }
        let local = ["kind": "local"]
        let worktree = ["kind": "newWorktree", "base": "refs/heads/topic"]
        for location in [local, worktree] {
            let valid = try request("project", "edit", location)
            #expect(try project.followUp(method: "thread.start", body: valid) == nil)
            #expect(throws: ServiceFailure.denied) { try chat.followUp(method: "thread.start", body: valid) }
            for mode in [nil, "chat", "other"] {
                let edited = try request(mode, "edit", location)
                #expect(throws: ServiceFailure.denied) {
                    try project.followUp(method: "thread.start", body: edited)
                }
            }
        }
        for mode in [nil, "chat"] {
            let input = try request(mode, "read", local)
            #expect(try chat.followUp(method: "thread.start", body: input) == nil)
            #expect(throws: ServiceFailure.denied) { try project.followUp(method: "thread.start", body: input) }
        }
        for location in [["kind": "newWorktree"], ["kind": "local", "base": "main"], ["kind": "foreign"]] {
            let invalid = try request("project", "edit", location)
            #expect(throws: ServiceFailure.denied) { try project.followUp(method: "thread.start", body: invalid) }
        }
        let privileged = Data(#"{"threadId":"thread","access":"edit"}"#.utf8)
        #expect(throws: ServiceFailure.invalidRequest) {
            try chat.followUp(method: "turn.start", body: privileged)
        }
        let snapshot = Data(
            #"{"thread":{"threadId":"t","ownerId":"d","projectId":"p","accountId":"a","agent":"codex","location":{"kind":"local"},"access":"read"}}"#
                .utf8)
        #expect(throws: ServiceFailure.denied) { try project.checkThread(snapshot, threadID: "t", ownerID: "d") }
        try chat.checkThread(snapshot, threadID: "t", ownerID: "d")
    }

    @Test func evenAnIdenticalGrantCannotRestoreChatDraftsAsProjectPrompts() throws {
        let chat = DraftScope(deviceID: "d", clientID: "c", projectID: "p", accountID: "a")
        let project = DraftScope(
            deviceID: "d", clientID: "c", projectID: "p", accountID: "a",
            subscriptionProject: true)
        #expect(chat != project)
        let legacy = Data(#"{"deviceID":"d","clientID":"c","projectID":"p","accountID":"a"}"#.utf8)
        #expect(try JSONDecoder().decode(DraftScope.self, from: legacy) == chat)
        #expect(try JSONDecoder().decode(DraftScope.self, from: JSONEncoder().encode(project)) == project)
        var pending = SavedDraft(text: "test", requestID: "same")
        pending.explicitChat = true
        let old = SavedDraft(text: "test", requestID: "same")
        var window = SavedWindow(fresh: pending)
        let acceptedOld = window.acknowledge(old, threadID: nil)
        let acceptedPending = window.acknowledge(pending, threadID: nil)
        #expect(!acceptedOld && acceptedPending)
        #expect(window.fresh.explicitChat == nil)
    }
}
