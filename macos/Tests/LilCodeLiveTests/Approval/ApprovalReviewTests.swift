import Foundation
import HTTPTypes
import LilCodeLive
import LilCodeSDK
import OpenAPIRuntime
import Testing

/// Exercise the same generated thread.read decoding as the app, with no socket or profile.
private struct ApprovalReply: ClientTransport {
    let page: String

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        guard operationID == "threadRead" else { throw LilCodeAPI.Failure.invalidRequest }
        return (HTTPResponse(status: .ok, headerFields: [.contentType: "application/json"]), HTTPBody(page))
    }
}

struct ApprovalReviewTests {
    private let demo = #"{"kind":"demo","description":"Record a simulated tool result"}"#
    private let command = """
        {"kind":"command","command":"make test","cwd":"/project/subdir","scope":"once","reason":null}
        """
    private let patch = """
        {"kind":"fileChange","cwd":"/project","scope":"once","reason":"Update the notes",
         "changes":[{"path":"docs/before","kind":{"type":"update","move_path":"docs/after"},"diff":"+line\\n"},
                    {"path":"/project/test.md","kind":{"type":"add"},"diff":"+test"}]}
        """

    private func snapshot(
        _ action: String, agent: String = "codex", approvalID: String = "a1", cwd: String = "/project",
        status: String = "waiting", access: String = "edit", scope: String = "once",
        choices: String = #""allowOnce","deny""#
    ) async throws -> LilCodeAPI.Transcript {
        let account = agent == "fake" ? "null" : #""account""#
        let page = """
            {"seq":4,"items":[],"turns":[],"thread":{
               "threadId":"t1","ownerId":"d1","projectId":"p1","turnId":"u1","path":"/project",
               "title":"Session","location":{"kind":"local"},"agent":"\(agent)","accountId":\(account),
               "status":"\(status)","access":"\(access)","updatedAt":1},
             "pending":[{"threadId":"t1","turnId":"u1","approvalId":"\(approvalID)","agent":"\(agent)",
                 "cwd":"\(cwd)","scope":"\(scope)","choices":[\(choices)],"expiresAt":1700000000123,
                 "action":\(action)}]}
            """
        let url = try #require(URL(string: "https://example.invalid"))
        return try await LilCodeAPI(serverURL: url, transport: ApprovalReply(page: page)).readTranscript(id: "t1")
    }

    private func review(
        _ page: LilCodeAPI.Transcript, pending: [LilCodeAPI.Approval]? = nil,
        ownerID: String = "d1", projectID: String = "p1", accountID: String? = "account",
        now: UInt64 = 1_700_000_000_000, subscription: Bool = false
    ) -> ApprovalReview {
        ApprovalReview(
            pending: pending ?? page.pending, thread: page.thread, ownerID: ownerID, projectID: projectID,
            accountID: accountID, now: now, subscriptionProject: subscription)
    }

    private let offline = """
        {"kind":"command","cwd":"/project","command":"make test","isolatedCopy":true,"network":false}
        """
    private let editFile = """
        {"kind":"fileChange","cwd":"/project",
         "changes":[{"type":"diff","path":"docs/note.txt","oldText":"before","newText":"after"}]}
        """

    @Test(arguments: ["codex", "claude"])
    func projectToolsRequireExactOfflineOrSingleFilePreviews(_ agent: String) async throws {
        let page = try await snapshot(offline, agent: agent)
        let prompt = review(page, subscription: true)
        #expect(prompt.canDecide && prompt.details.contains("temporary offline copy"))
        #expect(prompt.details.contains("won’t be written back"))
        #expect(prompt.details.contains("make test"))
        #expect(!review(page).canDecide)
        let file = try await review(snapshot(editFile, agent: agent), subscription: true)
        #expect(file.canDecide && file.summary == "Change one file")
        for part in ["docs/note.txt", "before", "after"] { #expect(file.details.contains(part)) }
        let creating = editFile.replacingOccurrences(of: "\"before\"", with: "null")
        let create = try await review(snapshot(creating, agent: agent), subscription: true)
        #expect(create.canDecide && create.summary == "Create one file")
        #expect(!file.permits(.allowOnce, current: create, now: 1_700_000_000_000))
        #expect(try await !review(snapshot(editFile, agent: agent, access: "read"), subscription: true).canDecide)
        #expect(try await !review(snapshot(command, agent: agent), subscription: true).canDecide)
        for bad in [
            offline.replacingOccurrences(of: "true", with: "1"),
            offline.replacingOccurrences(of: "true", with: "false"),
            offline.replacingOccurrences(of: "false", with: "true"),
            offline.replacingOccurrences(of: "false", with: "0"),
            offline.replacingOccurrences(of: #","network":false"#, with: ""),
            offline.replacingOccurrences(of: "make test", with: "make\\ntest"),
            offline.replacingOccurrences(of: "/project", with: "/project/other"),
            offline.replacingOccurrences(of: "false", with: #"false,"other":1"#),
            editFile.replacingOccurrences(of: "docs/", with: "../"),
            editFile.replacingOccurrences(of: "docs/", with: "/project/"),
            editFile.replacingOccurrences(of: #""before""#, with: "false"),
            editFile.replacingOccurrences(of: #""after""#, with: "null"),
            editFile.replacingOccurrences(of: "}]", with: "},{}]"),
            editFile.replacingOccurrences(of: "diff", with: "replace"),
        ] {
            #expect(try await !review(snapshot(bad, agent: agent), subscription: true).canDecide)
        }
    }

    @Test func acceptsTheIsolatedFakeAgentOnlyForItsExactDemoPreview() async throws {
        let page = try await snapshot(demo, agent: "fake", access: "read", choices: #""deny","allowOnce""#)
        let shown = review(page, accountID: nil)
        #expect(shown.summary == "Record a simulated tool result")
        #expect(shown.approval?.approvalID == "a1" && shown.refusal == nil)
        #expect(shown.permits(.allowOnce, current: shown, now: 1_700_000_000_122))
        #expect(shown.permits(.deny, current: shown, now: 1_700_000_000_122))
        #expect(!shown.permits(.allowOnce, current: shown, now: 0))
        #expect(!shown.permits(.allowOnce, current: shown, now: 1_700_000_000_123))
        #expect(!review(page, accountID: nil, now: 1_700_000_000_123).canDecide)
        #expect(try await !review(snapshot(demo)).canDecide)
        #expect(try await !review(snapshot(command, agent: "fake"), accountID: nil).canDecide)
    }

    @Test func displaysTheCompleteCommandAndIdentityAsPlainText() async throws {
        let action = """
            {"kind":"command","command":"printf 'café' && make test \\"quoted\\"\\nnext",
             "cwd":"/project/subdir","scope":"once","reason":"before\\u202Eafter"}
            """
        let shown = try await review(snapshot(action))
        #expect(shown.canDecide && shown.summary == "Run a command")
        for field in ["d1", "p1", "account", "t1", "u1", "a1", "1700000000123", "once", "/project/subdir"] {
            #expect(shown.details.contains(field))
        }
        #expect(!shown.details.contains("\u{202e}"))
        let json = try #require(shown.details.components(separatedBy: "Complete action\n").last)
        let displayed = try JSONSerialization.jsonObject(with: Data(json.utf8)) as? NSDictionary
        let expected = try JSONSerialization.jsonObject(with: Data(action.utf8)) as? NSDictionary
        #expect(displayed == expected)
    }

    @Test func decisionRequiresAnUnchangedRequestInOneWaitingTurn() async throws {
        let page = try await snapshot(command)
        let shown = review(page)
        let changed = try await snapshot(command.replacingOccurrences(of: "make test", with: "make all"))
        let replacement = try await snapshot(command, approvalID: "a2")
        for current in [
            review(changed), review(replacement), review(page, pending: []),
            review(page, pending: page.pending + replacement.pending),
            review(page, ownerID: "other"), review(page, projectID: "other"),
            review(page, accountID: "other"), review(page, accountID: nil),
        ] {
            #expect(!shown.permits(.allowOnce, current: current, now: 1_700_000_000_100))
            #expect(!shown.permits(.deny, current: current, now: 1_700_000_000_100))
        }
        // Swift normally compares these canonically equivalent strings as equal.
        let first = try await review(snapshot(command.replacingOccurrences(of: "make test", with: "echo é")))
        let second = try await review(
            snapshot(command.replacingOccurrences(of: "make test", with: "echo e\u{301}")))
        #expect(first.canDecide && second.canDecide)
        #expect(first != second)
        #expect(!first.permits(.allowOnce, current: second, now: 1_700_000_000_100))
    }

    @Test func refusesUnverifiedScopesAndAmbiguousCommands() async throws {
        for page in try await [
            snapshot(command, status: "completed"), snapshot(command, status: "unknown"),
            snapshot(command, access: "owner"), snapshot(command, agent: "newAgent"),
            snapshot(command, choices: #""allowOnce","allowOnce""#),
            snapshot(command, choices: #""allowOnce","deny","always""#),
            snapshot(command, scope: "session"), snapshot(command, cwd: "/other"),
            snapshot(command.replacingOccurrences(of: "once", with: "session")),
            snapshot(command.replacingOccurrences(of: "make test", with: " ")),
            snapshot(command.replacingOccurrences(of: "/project/subdir", with: "/project/../outside")),
            snapshot(command.replacingOccurrences(of: "/project/subdir", with: "/project-copy/subdir")),
            snapshot(command.replacingOccurrences(of: "null", with: #"null,"network":true"#)),
            snapshot(#"{"kind":"future","scope":"once"}"#),
        ] {
            let blocked = review(page)
            #expect(!blocked.canDecide && blocked.approval == nil && blocked.refusal != nil)
            #expect(!blocked.permits(.deny, current: blocked, now: 1_700_000_000_100))
        }
    }

    @Test func codexEditsRequireEveryPatchAndMoveToBeReviewable() async throws {
        let shown = try await review(snapshot(patch))
        #expect(shown.canDecide && shown.summary == "Change 2 files")
        for field in ["docs/before", "docs/after", "/project/test.md", "+line", "+test", "Update the notes"] {
            #expect(shown.details.contains(field))
        }
        #expect(try await !review(snapshot(patch, access: "read")).canDecide)
        for (field, replacement) in [
            ("docs/after", "/outside"), ("docs/before", "../escape"), ("docs/after", "test.md"),
            ("move_path", "other"), ("update", "future"), ("+test", ""),
            ("docs/before", "../\u{301}other"),
            (#""move_path""#, #""movePath":"extra","move_path""#),
        ] {
            let page = try await snapshot(patch.replacingOccurrences(of: field, with: replacement))
            #expect(!review(page).canDecide)
        }
    }

    @Test func openCodeRequiresAnExactMatchBetweenInputAndPreview() async throws {
        let edit = """
            {"kind":"fileChange","cwd":"/project","scope":"once","title":"Edit","toolCallId":"f1",
             "rawInput":{"path":"note","oldString":"one","newString":"two","replaceAll":false},
             "changes":[{"type":"diff","path":"/project/note","oldText":"one line","newText":"two line"}]}
            """
        let run = """
            {"kind":"command","cwd":"/project","scope":"once","title":"Check","toolCallId":"c1",
             "rawInput":{"command":"make test","workdir":"/project"},"command":"make test"}
            """
        for action in [edit, run] {
            let shown = try await review(snapshot(action, agent: "opencode"))
            #expect(shown.canDecide && shown.details.contains("rawInput"))
        }
        for bad in [
            edit.replacingOccurrences(of: "one line", with: "one one"),
            edit.replacingOccurrences(of: "two line", with: "something else"),
            edit.replacingOccurrences(of: "false", with: "true"),
            edit.replacingOccurrences(of: "/project/note", with: "/project/another"),
            run.replacingOccurrences(of: #""workdir""#, with: #""cwd":"/project","workdir""#),
            run.replacingOccurrences(of: #""command":"make test"}"#, with: #""command":"another"}"#),
        ] {
            let page = try await snapshot(bad, agent: "opencode")
            #expect(!review(page).canDecide)
        }
    }
}
