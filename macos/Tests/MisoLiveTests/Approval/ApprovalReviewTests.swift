import Foundation
import HTTPTypes
import MisoLive
import MisoSDK
import OpenAPIRuntime
import Testing

/// Exercise the same generated thread.read decoding as the app, with no socket or profile.
private struct ApprovalReply: ClientTransport {
    let page: String

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        guard operationID == "threadRead" else { throw MisoAPI.Failure.invalidRequest }
        return (HTTPResponse(status: .ok, headerFields: [.contentType: "application/json"]), HTTPBody(page))
    }
}

struct ApprovalReviewTests {
    private let demo = #"{"kind":"demo","description":"Record a simulated tool result"}"#
    private let providerCommand = """
        {"kind":"command","command":"make test","cwd":"/project/subdir","scope":"once","reason":null}
        """
    private let providerPatch = """
        {"kind":"fileChange","cwd":"/project","scope":"once","reason":"Update the notes",
         "changes":[{"path":"docs/before","kind":{"type":"update","move_path":"docs/after"},"diff":"+line\\n"},
                    {"path":"/project/test.md","kind":{"type":"add"},"diff":"+test"}]}
        """

    private func snapshot(
        _ action: String, agent: String = "codex", approvalID: String = "a1", cwd: String = "/project",
        status: String = "waiting", access: String = "edit", scope: String = "once",
        choices: String = #""allowOnce","deny""#, accountID: String? = "account", projectID: String? = "p1",
        turnID: String? = "u1", turnStatus: String = "waiting", finished: Bool = false, turnAccess: String? = nil,
        archived: Bool = false
    ) async throws -> MisoAPI.Transcript {
        let account = accountID.map { #""\#($0)""# } ?? "null"
        let project = projectID.map { #""\#($0)""# } ?? "null"
        let turn =
            turnID.map {
                """
                {"threadId":"t1","ownerId":"d1","turnId":"\($0)","startedAt":1,"number":1,
                 "finishedAt":\(finished ? "2" : "null"),
                 "status":"\(turnStatus)","access":"\(turnAccess ?? access)"}
                """
            } ?? ""
        let page = """
            {"cursor":"start","seq":4,"entries":[],"turns":[\(turn)],"thread":{
               "threadId":"t1","ownerId":"d1","projectId":\(project),"turnId":"u1","path":"/project",
               "title":"Session","location":{"kind":"local"},"agent":"\(agent)","accountId":\(account),
               "status":"\(status)","access":"\(access)","updatedAt":1,"archived":\(archived)},
             "pending":[{"threadId":"t1","turnId":"u1","approvalId":"\(approvalID)","agent":"\(agent)",
                 "cwd":"\(cwd)","scope":"\(scope)","choices":[\(choices)],"expiresAt":1700000000123,
                 "action":\(action)}]}
            """
        let url = try #require(URL(string: "https://example.invalid"))
        return try await MisoAPI(serverURL: url, transport: ApprovalReply(page: page)).readTranscript(id: "t1")
    }

    private func review(
        _ page: MisoAPI.Transcript, pending: [MisoAPI.Approval]? = nil,
        ownerID: String = "d1", projectID: String? = "p1", accountID: String = "account",
        now: UInt64 = 1_700_000_000_000, subscription: Bool = false
    ) -> ApprovalReview {
        ApprovalReview(
            pending: pending ?? page.pending, thread: page.thread, turn: page.turns.last,
            ownerID: ownerID, projectID: projectID, accountID: accountID, now: now, subscription: subscription)
    }

    private let offline = """
        {"kind":"command","cwd":"/project","command":"make test","isolatedCopy":true,"network":false}
        """
    private let editFile = """
        {"kind":"fileChange","cwd":"/project",
         "changes":[{"type":"diff","path":"docs/note.txt","oldText":"before","newText":"after"}]}
        """

    @Test(arguments: ["codex", "claude"], [true, false])
    func projectToolsRequireExactOfflineOrSingleFilePreviews(_ agent: String, _ subscription: Bool) async throws {
        let page = try await snapshot(offline, agent: agent)
        let prompt = review(page, subscription: subscription)
        if agent == "claude" && !subscription {
            #expect(!prompt.canDecide)
            return
        }
        #expect(prompt.details.contains(subscription ? "Subscription" : "API key · billed separately"))
        #expect(prompt.canDecide && prompt.details.contains("temporary offline copy"))
        #expect(prompt.details.contains("won’t be written back"))
        #expect(prompt.details.hasPrefix("\(prompt.summary)\nFolder  \"/project\"\nCommand  \"make test\"\n"))
        let file = try await review(snapshot(editFile, agent: agent), subscription: subscription)
        #expect(file.canDecide && file.summary == "Change one file")
        #expect(file.details.hasPrefix("\(file.summary)\nFolder  \"/project\"\nFile  \"docs/note.txt\"\n"))
        for part in ["docs/note.txt", "before", "after"] { #expect(file.details.contains(part)) }
        let creating = editFile.replacingOccurrences(of: "\"before\"", with: "null")
        let create = try await review(snapshot(creating, agent: agent), subscription: subscription)
        #expect(create.canDecide && create.summary == "Create one file")
        #expect(!file.permits(.allowOnce, current: create, now: 1_700_000_000_000))
        #expect(
            try await !review(snapshot(editFile, agent: agent, access: "read"), subscription: subscription)
                .canDecide)
        #expect(try await !review(snapshot(providerCommand, agent: agent), subscription: subscription).canDecide)
        for bad in [
            providerPatch, providerCommand,
            offline.replacingOccurrences(of: "make test", with: "-e"),
            offline.replacingOccurrences(of: "make test", with: " make test"),
            offline.replacingOccurrences(of: "make test", with: String(repeating: "a", count: 4097)),
            offline.replacingOccurrences(of: "true", with: "1"),
            offline.replacingOccurrences(of: "true", with: "false"),
            offline.replacingOccurrences(of: "false", with: "true"),
            offline.replacingOccurrences(of: "false", with: "0"),
            offline.replacingOccurrences(of: #","network":false"#, with: ""),
            offline.replacingOccurrences(of: "make test", with: "make\\ntest"),
            offline.replacingOccurrences(of: "make test", with: "make\\u2028test"),
            offline.replacingOccurrences(of: "/project", with: "/project/other"),
            offline.replacingOccurrences(of: "false", with: #"false,"other":1"#),
            editFile.replacingOccurrences(of: "docs/", with: "../"),
            editFile.replacingOccurrences(of: "docs/", with: "../\u{301}"),
            editFile.replacingOccurrences(of: "docs/", with: "docs/../"),
            editFile.replacingOccurrences(of: "docs/", with: "docs//"),
            editFile.replacingOccurrences(of: "docs/", with: "./"),
            editFile.replacingOccurrences(of: "docs/", with: "/"),
            editFile.replacingOccurrences(of: "before", with: "after"),
            editFile.replacingOccurrences(of: "after", with: "\\u0000"),
            editFile.replacingOccurrences(of: "docs/", with: "abc\\u2029/"),
            editFile.replacingOccurrences(of: "docs/", with: "/project/"),
            editFile.replacingOccurrences(of: #""before""#, with: "false"),
            editFile.replacingOccurrences(of: #""after""#, with: "null"),
            editFile.replacingOccurrences(of: "}]", with: "},{}]"),
            editFile.replacingOccurrences(of: "diff", with: "replace"),
        ] {
            #expect(try await !review(snapshot(bad, agent: agent), subscription: subscription).canDecide)
        }
    }

    @Test func acceptsTheIsolatedFakeAgentOnlyForItsExactDemoPreview() async throws {
        let page = try await snapshot(demo, agent: "fake", choices: #""deny","allowOnce""#)
        let shown = review(page)
        #expect(shown.summary == "Record a simulated tool result")
        #expect(shown.approval?.approvalID == "a1" && shown.refusal == nil)
        #expect(shown.permits(.allowOnce, current: shown, now: 1_700_000_000_122))
        #expect(shown.permits(.deny, current: shown, now: 1_700_000_000_122))
        #expect(!shown.permits(.allowOnce, current: shown, now: 0))
        #expect(!shown.permits(.allowOnce, current: shown, now: 1_700_000_000_123))
        #expect(!review(page, now: 1_700_000_000_123).canDecide)
        #expect(try await !review(snapshot(demo)).canDecide)
        #expect(try await !review(snapshot(offline, agent: "fake")).canDecide)
        #expect(try await !review(snapshot(demo, agent: "fake", accountID: nil)).canDecide)
    }

    @Test(arguments: ["none", "read"])
    func commandAndFileApprovalsRequireExplicitEditAccessOnThisTurn(_ access: String) async throws {
        for (action, subscription) in [(offline, false), (editFile, false), (offline, true), (editFile, true)] {
            let shown = try await review(snapshot(action), subscription: subscription)
            try #require(shown.canDecide)
            for page in try await [
                snapshot(action, access: access), snapshot(action, access: access, turnAccess: "edit"),
                snapshot(action, turnAccess: access), snapshot(action, projectID: nil),
                snapshot(action, turnID: nil), snapshot(action, turnID: "previous"),
                snapshot(action, turnStatus: "completed"), snapshot(action, finished: true),
                snapshot(action, archived: true),
            ] {
                let current = review(page, projectID: page.thread.projectID, subscription: subscription)
                #expect(!current.canDecide)
                #expect(!shown.permits(.allowOnce, current: current, now: 1_700_000_000_100))
                #expect(!shown.permits(.deny, current: current, now: 1_700_000_000_100))
            }
        }
    }

    @Test func displaysTheCompleteActionAndIdentityAsPlainText() async throws {
        let command = offline.replacingOccurrences(
            of: "make test", with: #"printf 'café' && make test \"quoted\""#)
        let file = editFile.replacingOccurrences(of: "after", with: "before\\u202Eafter\\nnext")
        for action in [command, file] {
            let shown = try await review(snapshot(action))
            try #require(shown.canDecide)
            for field in ["d1", "p1", "account", "t1", "u1", "a1", "1700000000123", "once", "/project"] {
                #expect(shown.details.contains(field))
            }
            #expect(!shown.details.contains("\u{202e}"))
            let json = try #require(shown.details.components(separatedBy: "Complete action\n").last)
            let displayed = try JSONSerialization.jsonObject(with: Data(json.utf8)) as? NSDictionary
            let expected = try JSONSerialization.jsonObject(with: Data(action.utf8)) as? NSDictionary
            #expect(displayed == expected)
        }
    }

    @Test func decisionRequiresAnUnchangedRequestInOneWaitingTurn() async throws {
        let page = try await snapshot(offline)
        let shown = review(page)
        try #require(shown.canDecide && review(page, subscription: true).canDecide)
        let changed = try await snapshot(offline.replacingOccurrences(of: "make test", with: "make all"))
        let replacement = try await snapshot(offline, approvalID: "a2")
        for current in [
            review(changed), review(replacement), review(page, pending: []),
            review(page, pending: page.pending + replacement.pending),
            review(page, ownerID: "other"), review(page, projectID: "other"),
            review(page, accountID: "other"), review(page, projectID: nil), review(page, subscription: true),
        ] {
            #expect(!shown.permits(.allowOnce, current: current, now: 1_700_000_000_100))
            #expect(!shown.permits(.deny, current: current, now: 1_700_000_000_100))
        }
        // Swift normally compares these canonically equivalent strings as equal.
        let first = try await review(snapshot(offline.replacingOccurrences(of: "make test", with: "echo é")))
        let second = try await review(
            snapshot(offline.replacingOccurrences(of: "make test", with: "echo e\u{301}")))
        #expect(first.canDecide && second.canDecide)
        #expect(first != second)
        #expect(!first.permits(.allowOnce, current: second, now: 1_700_000_000_100))
    }

    @Test func refusesUnverifiedScopesAndAmbiguousCommands() async throws {
        for page in try await [
            snapshot(offline, status: "completed"), snapshot(offline, status: "unknown"),
            snapshot(offline, access: "owner"), snapshot(offline, agent: "newAgent"),
            snapshot(offline, choices: #""allowOnce","allowOnce""#),
            snapshot(offline, choices: #""allowOnce","deny","always""#),
            snapshot(offline, scope: "session"), snapshot(offline, cwd: "/other"),
            snapshot(offline.replacingOccurrences(of: "make test", with: " ")),
            snapshot(offline.replacingOccurrences(of: "/project", with: "/project/../outside")),
            snapshot(offline.replacingOccurrences(of: "/project", with: "/project-copy")),
            snapshot(#"{"kind":"future","scope":"once"}"#),
            snapshot(providerCommand, agent: "opencode"), snapshot(offline, agent: "opencode"),
        ] {
            let blocked = review(page)
            #expect(!blocked.canDecide && blocked.approval == nil && blocked.refusal != nil)
            #expect(!blocked.permits(.deny, current: blocked, now: 1_700_000_000_100))
        }
    }
}
