import Foundation
import MisoSDK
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
        await #expect(throws: MisoAPI.Failure.invalidResponse) { try await fixtureAPI(duplicate).listAgents() }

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
        await #expect(throws: MisoAPI.Failure.invalidResponse) { try await fixtureAPI(conflict).listAccounts() }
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
        await #expect(throws: MisoAPI.Failure.invalidResponse) { try await fixtureAPI(conflict).listMethods() }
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
        await #expect(throws: MisoAPI.Failure.invalidRequest) { try await api.listThreads(projectID: " ") }
        await #expect(throws: MisoAPI.Failure.invalidRequest) { try await api.listWorktrees(projectID: "") }
        await #expect(throws: MisoAPI.Failure.invalidRequest) {
            try await api.listBranches(projectID: "p", threadID: "\0")
        }
        #expect(await transport.requests.isEmpty)
    }
}

extension WorkspaceReadFacadeTests {
    @Test func workspaceValidatesEveryListAndTheOptionalLayout() async throws {
        let agent = #"{"agent":"fake","available":true,"requiresAccount":false}"#
        let project = #"{"projectId":"p","name":"Project","trusted":true}"#
        let account =
            #"{"accountId":"a","name":"Local","agent":"fake","auth":"none","provider":"test","credentialStatus":"notRequired"}"#
        let row =
            #"{"threadId":"t","ownerId":"o","turnId":"u","agent":"fake","title":"Example","location":{"kind":"local"},"access":"none","status":"running","updatedAt":1}"#
        let response = """
            {"cursor":"start","agents":[\(agent)],"projects":[\(project)],"accounts":[\(account)],
             "threads":[\(row)],"sidebar":{"groupBy":"none","pinnedThreadIds":["t"],"sections":[]}}
            """
        let transport = RecordingTransport(response)
        let workspace = try await fixtureAPI(transport).readWorkspace()
        #expect(workspace.cursor == "start" && workspace.sidebar?.pinned == ["t"])
        #expect(workspace.threads.first?.threadID == "t" && workspace.projects.first?.projectID == "p")
        try await check(transport, "workspace.read")
        for item in [agent, project, account, row, #""t""#] {
            let invalid = response.replacingOccurrences(of: "[\(item)]", with: "[\(item),\(item)]")
            let api = try fixtureAPI(RecordingTransport(invalid))
            await #expect(throws: MisoAPI.Failure.invalidResponse) { try await api.readWorkspace() }
        }
    }
}

extension WorkspaceReadFacadeTests {
    @Test func streamValidatesNestedIdentitiesAndLayout() async throws {
        let invalid = [
            (
                "thread",
                #""thread":{"threadId":"","ownerId":"o","turnId":"u","agent":"fake","title":"T","location":{"kind":"local"},"access":"none","status":"running","updatedAt":1}"#
            ),
            (
                "approval",
                #""threadId":"t","turnId":"u","approval":{"threadId":"other","turnId":"u","agent":"fake","approvalId":"a","action":{},"cwd":"","scope":"once","choices":[],"expiresAt":1}"#
            ),
            (
                "question",
                #""threadId":"t","turnId":"u","question":{"threadId":"t","turnId":"old","questionId":"q","fields":[],"expiresAt":1}"#
            ),
            ("sidebar", #""sidebar":{"groupBy":"host","pinnedThreadIds":["t","t"],"sections":[]}"#),
            (
                "text",
                #""threadId":"t","turnId":"u","entryId":"","ownerId":"o","position":1,"offset":0,"text":"message""#
            ),
        ]
        for (name, fields) in invalid {
            let frame = "event: \(name)\nid: c\ndata: {\"cursor\":\"c\",\"type\":\"\(name)\",\(fields)}\n\n"
            let api = try fixtureAPI(RecordingTransport(frame, contentType: "text/event-stream"))
            await #expect(throws: MisoAPI.Failure.invalidResponse) {
                for try await _ in try await api.events(after: "start") {}
            }
        }
    }

    @Test func aLargeRecordAndAnUnknownLastFrameAdvanceOnlyTogether() async throws {
        let output = String(repeating: "x", count: 32768)
        let entry = """
            {"threadId":"t","turnId":"u","entryId":"e","ownerId":"o","position":1,
             "kind":"tool","state":"completed","call":{"type":"other"},"output":"\(output)"}
            """.replacingOccurrences(of: "\n", with: "")
        let frames =
            "event: entry\ndata: {\"type\":\"entry\",\"cursor\":\"c\",\"entry\":\(entry)}\n\n"
            + "event: future\nid: c\ndata: {\"type\":\"future\",\"cursor\":\"c\"}\n\n"
        let api = try fixtureAPI(RecordingTransport(frames, contentType: "text/event-stream"))
        var stream = try await api.events(after: "start").makeAsyncIterator()
        guard case .saved("c", let changes) = try await stream.next(),
            case .entry(let record) = changes.first
        else {
            Issue.record("Missing saved entry")
            return
        }
        #expect(changes.count == 1 && record.kind == .tool(state: "completed", call: .other, output: output))
        #expect(try await stream.next() == nil)
    }
}
