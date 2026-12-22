import Foundation
import LilCodeSDK
import Testing

struct WorkspaceReadFacadeTests {
    private func check(_ transport: RecordingTransport, _ method: String, _ body: String = "{}") async throws {
        let calls = await transport.requests
        try #require(calls.count == 1)
        #expect(calls[0].request.path == "/v1/\(method)")
        let data = try #require(calls[0].body)
        let sent = try JSONSerialization.jsonObject(with: data) as? NSDictionary
        let expected = try JSONSerialization.jsonObject(with: Data(body.utf8)) as? NSDictionary
        #expect(sent == expected)
    }

    @Test func availableToolsAndSavedAccountsAreIndependentAndUnambiguous() async throws {
        let codex = #"{"agent":"codex","available":true,"requiresAccount":true}"#
        let claude = #"{"agent":"claude","available":false,"requiresAccount":true}"#
        let agentList = RecordingTransport(#"{"agents":[\#(codex),\#(claude)]}"#)
        let tools = try await fixtureAPI(agentList).listAgents()
        #expect(tools.map(\.agent) == ["codex", "claude"] && tools.map(\.available) == [true, false])
        #expect(tools.allSatisfy { $0.requiresAccount })
        try await check(agentList, "agent.list")
        let duplicate = RecordingTransport(#"{"agents":[\#(codex),\#(codex)]}"#)
        await #expect(throws: LilCodeAPI.Failure.invalidResponse) { try await fixtureAPI(duplicate).listAgents() }

        let entry = """
            {"accountId":"a","name":"Work","agent":"claude","provider":"anthropic",
            "auth":"subscription","credentialStatus":"reauthenticationRequired"}
            """
        let accountList = RecordingTransport(#"{"accounts":[\#(entry)]}"#)
        let accounts = try await fixtureAPI(accountList).listAccounts()
        let first = try #require(accounts.first)
        #expect(first.accountID == "a" && first.agent == "claude" && first.name == "Work")
        #expect(first.auth == "subscription" && first.credentialStatus == "reauthenticationRequired")
        try await check(accountList, "account.list")
        let conflict = RecordingTransport(#"{"accounts":[\#(entry),\#(entry)]}"#)
        await #expect(throws: LilCodeAPI.Failure.invalidResponse) { try await fixtureAPI(conflict).listAccounts() }
    }

    // Mirrors the conflicting catalog and unknown grant scenarios in the Rust client tests.
    @Test func discoverySeparatesMethodRequirementsFromActualClientPermissions() async throws {
        let access = RecordingTransport(
            #"{"clientId":"c1","accountId":"a1","projectId":"p1","scopes":["read","futureScope"],"admin":true}"#)
        let client = try await fixtureAPI(access).currentClient()
        #expect(client.clientID == "c1" && client.accountID == "a1" && client.projectID == "p1")
        #expect(client.scopes == ["read", "futureScope"])
        try await check(access, "client.current")

        let method = #"{"name":"turn.steer","grant":"run","mutation":true,"summary":"Steer","futureHint":{}}"#
        let catalog = RecordingTransport(
            """
            {"methods":[\(method),{"name":"future.run","grant":"future","mutation":false,"summary":"Future"}]}
            """)
        let methods = try await fixtureAPI(catalog).listMethods()
        #expect(methods.map(\.name) == ["turn.steer", "future.run"])
        #expect(methods.map(\.grant) == ["run", "future"])
        #expect(methods.map(\.mutation) == [true, false])
        try await check(catalog, "api.list")

        let changed = method.replacingOccurrences(of: "true", with: "false")
        let conflict = RecordingTransport(#"{"methods":[\#(method),\#(changed)]}"#)
        await #expect(throws: LilCodeAPI.Failure.invalidResponse) { try await fixtureAPI(conflict).listMethods() }
        try await check(conflict, "api.list")
    }

    @Test func projectsIncludeUnboundAndUntrustedEntriesInServerOrder() async throws {
        let transport = RecordingTransport(
            """
            {"projects":[
              {"projectId":"p2","name":"Other","path":null,"trusted":false,"extra":true},
              {"projectId":"p1","name":"Example","path":"sample","trusted":true}
            ]}
            """)
        let projects = try await fixtureAPI(transport).listProjects()
        #expect(projects.map(\.projectID) == ["p2", "p1"])
        #expect(projects.map(\.path) == [nil, "sample"])
        #expect(projects.map(\.trusted) == [false, true])
        try await check(transport, "project.list")
    }

    @Test func checkoutQueriesKeepProjectAndOptionalThreadSeparate() async throws {
        let branches = RecordingTransport(
            #"{"branch":null,"head":"0123","branches":[{"name":"main","head":"4567"}]}"#)
        let list = try await fixtureAPI(branches).listBranches(projectID: "p", threadID: "t")
        #expect(list.branch == nil && list.head == "0123")
        #expect(list.branches.first?.name == "main" && list.branches.first?.head == "4567")
        try await check(branches, "git.branch.list", #"{"projectId":"p","threadId":"t"}"#)

        let trees = RecordingTransport(
            """
            {"worktrees":[{"threadId":"t","baseCommit":"0123","state":"newState",
              "affectedThreadIds":["t","f"],"expectedState":null}]}
            """)
        let result = try await fixtureAPI(trees).listWorktrees(projectID: "p")
        let tree = try #require(result.first)
        #expect(tree.threadID == "t" && tree.baseCommit == "0123")
        #expect(tree.affectedThreadIDs == ["t", "f"] && tree.state == "newState")
        #expect(tree.expectedState == nil)
        try await check(trees, "worktree.list", #"{"projectId":"p"}"#)
    }

    @Test func invalidScopeFiltersNeverBecomeUnfilteredReads() async throws {
        let transport = RecordingTransport("{}")
        let api = try fixtureAPI(transport)
        await #expect(throws: LilCodeAPI.Failure.invalidRequest) { try await api.listThreads(projectID: " ") }
        await #expect(throws: LilCodeAPI.Failure.invalidRequest) { try await api.listWorktrees(projectID: "") }
        await #expect(throws: LilCodeAPI.Failure.invalidRequest) {
            try await api.listBranches(projectID: "p", threadID: "\0")
        }
        #expect(await transport.requests.isEmpty)
    }
}
