import Foundation
import MisoSDK
import Testing

struct TranscriptReadFacadeTests {
    // Based on server/crates/client/tests/compatibility.rs, including the open approval action.
    private let head = """
        {"threadId":"t1","projectId":"p1","ownerId":"d1","title":"Demo","agent":"fake",
         "turnId":"u2","status":"waiting","updatedAt":18446744073709551615,"access":"read","futureThread":true,
         "accountId":"18446744073709551615","model":"test","effort":"futureEffort","pinned":true,"archived":false,
         "baseCommit":"1234","path":"sample","location":{"kind":"newWorktree","base":"main"},
         "origin":{"operation":"fork","sourceThreadId":"t0","sourceTurnId":"u0","inheritedTurns":1,
                   "providerContext":"fresh","filesRestored":false,"futureOrigin":4}}
        """
    private let action = #"{"kind":"futureAction","parameters":{"command":["fake"],"mode":"new","extra":null}}"#
    private let demo = #"{"kind":"demo","description":"Record a simulated tool result"}"#

    private func page(_ action: String, older: Bool = false) -> String {
        let turn = older ? "u1" : "u2"
        let status = older ? "completed" : "waiting"
        let contents =
            older
            ? """
            {"threadId":"t1","ownerId":"d1","turnId":"u1","entryId":"m1","position":1,"kind":"message","role":"user","text":"ask",
             "attachments":[{"attachmentId":"f1","projectId":"p1","ownerId":"d2","name":"note.txt",
                             "mediaType":"text/plain","byteLength":42}]},
            {"threadId":"t1","ownerId":"d1","turnId":"u1","entryId":"m2","position":2,"kind":"tool",
             "state":"completed","call":{"type":"other"},"output":"approved"},
            {"threadId":"t1","ownerId":"d1","turnId":"u1","entryId":"m3","position":3,"kind":"message","role":"assistant","text":"Done."}
            """
            : """
            {"threadId":"t1","ownerId":"d1","turnId":"u2","entryId":"m4","position":1,"kind":"message","role":"user","text":"ask"}
            """
        return """
            {"cursor":"start","seq":9223372036854775807,"before":\(older ? "null" : "2"),"futureSnapshot":{},
             "thread":\(head),
             "turns":[{"threadId":"t1","ownerId":"d1","turnId":"\(turn)","number":\(older ? 1 : 2),
                       "startedAt":11,"finishedAt":\(older ? "12" : "null"),
                       "status":"\(status)","access":"\(older ? "none" : "read")","error":null,"futureTurn":[2]}],
             "entries":[\(contents)],"question":null,
             "pending":[{"threadId":"t1","turnId":"u2","approvalId":"a1","agent":"fake","cwd":".",
               "action":\(action),"scope":"once","choices":["allowOnce","deny"],
               "expiresAt":18446744073709551615,"futureApproval":true}]}
            """
    }

    @Test func listAndReadAgreeOnServerMetadataAndFilters() async throws {
        let transport = RecordingTransport(#"{"threads":[\#(head)]}"#)
        let threads = try await fixtureAPI(transport).listThreads(projectID: "p1", includeArchived: true)
        let summary = try #require(threads.first)
        let transcript = try await fixtureAPI(RecordingTransport(page(demo))).readTranscript(id: "t1")
        #expect(summary == transcript.thread)
        #expect(summary.threadID == "t1" && summary.projectID == "p1" && summary.ownerID == "d1")
        #expect(summary.turnID == "u2" && summary.knownStatus == .waiting)
        #expect(summary.updatedAt == UInt64.max && summary.accountID == String(UInt64.max))
        #expect(summary.agent == "fake" && summary.model == "test" && summary.effort == "futureEffort")
        #expect(summary.pinned && !summary.archived && summary.access == "read")
        #expect(summary.location.kind == "newWorktree" && summary.location.base == "main")
        #expect(summary.baseCommit == "1234" && summary.path == "sample")
        #expect(summary.origin?.operation == "fork" && summary.origin?.sourceThreadID == "t0")
        #expect(summary.origin?.sourceTurnID == "u0" && summary.origin?.inheritedTurns == 1)
        let call = try #require(await transport.requests.first)
        #expect(call.request.path == "/v1/thread.list")
        let filter = try JSONSerialization.jsonObject(with: #require(call.body)) as? NSDictionary
        #expect(filter == ["projectId": "p1", "includeArchived": true] as NSDictionary)
    }

    @Test(arguments: ["", #""projectId":null,"#])
    func conversationsWithoutProjectsRetainAccountAndAccess(_ projectField: String) async throws {
        let thread = """
            {"threadId":"t1",\(projectField)"ownerId":"d1","title":"First question","agent":"codex",
             "accountId":"a1","turnId":"u1","status":"completed","updatedAt":1,
             "access":"none","location":{"kind":"local"}}
            """
        let list = try fixtureAPI(RecordingTransport(#"{"threads":[\#(thread)]}"#))
        let records = try await list.listThreads()
        let record = try #require(records.first)
        #expect(record.projectID == nil && record.path == nil)
        #expect(record.accountID == "a1" && record.access == "none")
        await #expect(throws: MisoAPI.Failure.invalidResponse) { try await list.listThreads(projectID: "p") }
        let page = """
            {"cursor":"start","seq":1,"thread":\(thread),"turns":[{"threadId":"t1","ownerId":"d1","turnId":"u1",
                "number":1,"startedAt":1,"access":"none","status":"completed"}],"entries":[],"pending":[]}
            """
        let transcript = try await fixtureAPI(RecordingTransport(page)).readTranscript(id: "t1")
        #expect(transcript.thread == record)
        #expect(transcript.turns.first?.access == "none")
    }

    @Test func olderPagesKeepTheHeadApprovalAndPublicToolOutput() async throws {
        let newest = try await fixtureAPI(RecordingTransport(page(demo))).readTranscript(id: "t1", limit: 1)
        #expect(newest.cursor == "start")
        #expect(newest.sequence == Int64.max && newest.before == 2 && newest.question == nil)
        #expect(newest.turns.first?.turnID == "u2" && newest.turns.first?.knownStatus == .waiting)
        #expect(newest.turns.first?.access == "read")
        let transport = RecordingTransport(page(demo, older: true))
        let older = try await fixtureAPI(transport).readTranscript(id: "t1", before: newest.before, limit: 1)
        #expect(older.before == nil && older.thread == newest.thread && older.pending == newest.pending)
        #expect(older.turns.first?.turnID == "u1" && older.turns.first?.knownStatus == .completed)
        #expect(older.turns.first?.access == "none" && older.thread.access == "read")
        let approval = try #require(older.pending.first)
        #expect(approval.threadID == "t1" && approval.turnID == "u2" && approval.approvalID == "a1")
        #expect(approval.kind == "demo" && approval.scope == "once" && approval.expiresAt == UInt64.max)
        #expect(approval.choices == ["allowOnce", "deny"] && approval.cwd == "." && approval.agent == "fake")
        try #require(older.entries.map(\.entryID) == ["m1", "m2", "m3"])
        #expect(older.entries.map(\.position) == [1, 2, 3])
        #expect(newest.turns.first?.startedAt == 11 && newest.turns.first?.finishedAt == nil)
        #expect(older.turns.first?.finishedAt == 12)
        guard case .message(let role, let text, let phase, let files) = older.entries.first?.kind else {
            Issue.record("Missing initial message")
            return
        }
        #expect(role == "user" && text == "ask" && phase == nil)
        #expect(older.entries[1].kind == .tool(state: "completed", call: .other, output: "approved"))
        #expect(older.entries[2].kind == .message(role: "assistant", text: "Done.", phase: nil, attachments: []))
        let file = try #require(files.first)
        #expect(file.attachmentID == "f1" && file.ownerID == "d2" && file.projectID == "p1")
        #expect(file.mediaType == "text/plain" && file.byteLength == 42 && file.name == "note.txt")
        let call = try #require(await transport.requests.first)
        #expect(call.request.path == "/v1/thread.read")
        let body = try JSONSerialization.jsonObject(with: #require(call.body)) as? NSDictionary
        #expect(body == ["threadId": "t1", "before": 2, "limit": 1] as NSDictionary)
    }

    private func history(_ payloads: [String]) -> String {
        let entries = payloads.enumerated().map { offset, payload in
            """
            {"threadId":"t1","ownerId":"d1","turnId":"u1","entryId":"e\(offset)",
             "position":\(offset * 2 + 1),\(payload)}
            """
        }.joined(separator: ",")
        return """
            {"cursor":"start","seq":1,"thread":\(head),"pending":[],"before":null,
             "turns":[{"threadId":"t1","ownerId":"d1","turnId":"u1","number":1,
                       "access":"read","startedAt":1,"finishedAt":2,"status":"completed"}],
             "entries":[\(entries)],
             "question":{"threadId":"t1","turnId":"u2","questionId":"q","expiresAt":18446744073709551615,
                         "fields":[\(field)]}}
            """
    }

    private let field = """
        {"fieldId":"f","header":"Scope","question":"What should change?","allowText":true,
         "options":[{"label":"Code","description":"Change the code"}]}
        """

    @Test func mixedHistoryKeepsGapsAndTheWaitingQuestionOnTheHead() async throws {
        let reply = history([
            #""kind":"message","role":"assistant","phase":"progress","text":"Checking""#,
            #""kind":"plan","explanation":null,"steps":[{"step":"Check","status":"inProgress"}]"#,
            #""kind":"tool","state":"failed","call":{"type":"command","command":"cargo test","exitCode":1},"output":"failed""#,
            #""kind":"future","text":{"unexpected":true}"#,
            #""kind":"question","state":"answered","fields":[\#(field)],"answers":[{"fieldId":"f","value":"Code"}]"#,
            #""kind":"compaction","state":"completed""#,
            #""kind":"message","role":"assistant","phase":"answer","text":"Done""#,
        ])
        let page = try await fixtureAPI(RecordingTransport(reply)).readTranscript(id: "t1", before: 2)
        #expect(page.entries.map(\.position) == [1, 3, 5, 7, 9, 11, 13])
        let question = try #require(page.question)
        #expect(question.threadID == "t1" && question.turnID == "u2" && question.questionID == "q")
        #expect(question.expiresAt == .max)
        let prompt = try #require(question.fields.first)
        #expect(prompt.fieldID == "f" && prompt.header == "Scope" && prompt.allowText)
        #expect(prompt.question == "What should change?" && prompt.options.first?.label == "Code")
        #expect(prompt.options.first?.description == "Change the code")
        let kinds = page.entries.map(\.kind)
        try #require(kinds.count == 7)
        #expect(kinds[0] == .message(role: "assistant", text: "Checking", phase: "progress", attachments: []))
        guard case .plan(nil, let steps) = kinds[1],
            case .question("answered", let fields, let answers) = kinds[4]
        else {
            Issue.record("Plan and question must stay in place")
            return
        }
        #expect(steps.first?.step == "Check" && steps.first?.status == "inProgress")
        #expect(fields == question.fields && answers.first?.fieldID == "f" && answers.first?.value == "Code")
        #expect(
            kinds[2]
                == .tool(state: "failed", call: .command(command: "cargo test", exitCode: 1), output: "failed"))
        #expect(kinds[3] == .unknown("future"))
        #expect(kinds[5] == .compaction(state: "completed"))
        #expect(kinds[6] == .message(role: "assistant", text: "Done", phase: "answer", attachments: []))
    }

    @Test func toolCallsAcceptWithheldDetailsAndUnfamiliarTypes() async throws {
        let calls = [
            #"{"type":"command","command":null,"exitCode":null}"#,
            #"{"type":"read","path":null}"#,
            #"{"type":"list","path":""}"#,
            #"{"type":"search","scope":null,"query":null}"#,
            #"{"type":"edit","path":null,"created":null,"added":null,"removed":null}"#,
            #"{"type":"edit","path":"main.rs","created":false,"added":3,"removed":1}"#,
            #"{"type":"future","path":42}"#,
        ]
        let reply = history(calls.map { #""kind":"tool","state":"running","call":\#($0),"output":null"# })
        let page = try await fixtureAPI(RecordingTransport(reply)).readTranscript(id: "t1")
        let expected: [MisoAPI.ToolCall] = [
            .command(command: nil, exitCode: nil), .read(path: nil), .list(path: ""),
            .search(query: nil, scope: nil), .edit(path: nil, created: nil, added: nil, removed: nil),
            .edit(path: "main.rs", created: false, added: 3, removed: 1), .other,
        ]
        let tools = expected.map { MisoAPI.Entry.Kind.tool(state: "running", call: $0, output: nil) }
        #expect(page.entries.map(\.kind) == tools)
    }

    @Test func unknownValuesAndNestedActionSurviveWithoutImplyingCompletionOrConsent() async throws {
        let reply = page(action)
            .replacingOccurrences(of: "waiting", with: "futureState")
            .replacingOccurrences(of: #""access":"read""#, with: #""access":"futureAccess""#)
            .replacingOccurrences(of: "allowOnce", with: "futureChoice")
            .replacingOccurrences(of: "once", with: "futureScope")
        let transport = RecordingTransport(reply)
        let transcript = try await fixtureAPI(transport).readTranscript(id: "t1", before: .max, limit: 100)
        #expect(transcript.thread.knownStatus == nil && transcript.thread.status == "futureState")
        #expect(transcript.thread.access == "futureAccess" && transcript.turns.first?.access == "futureAccess")
        #expect(transcript.turns.first?.knownStatus == nil && transcript.turns.first?.status == "futureState")
        let approval = try #require(transcript.pending.first)
        #expect(approval.kind == "futureAction" && approval.scope == "futureScope")
        #expect(approval.choices == ["futureChoice", "deny"])
        let parameters = try JSONSerialization.jsonObject(with: Data(approval.actionJSON.utf8)) as? NSDictionary
        let original = try JSONSerialization.jsonObject(with: Data(action.utf8)) as? NSDictionary
        #expect(parameters == original)
        let body = try #require(await transport.requests.first?.body)
        struct Cursor: Decodable { let before: UInt64 }
        #expect(try JSONDecoder().decode(Cursor.self, from: body).before == UInt64.max)
    }

    @Test func threadListsKeepLocalImportAndParentMetadataAndRejectAmbiguousIDs() async throws {
        let local = """
            {"threadId":"local","projectId":"p2","ownerId":"d1","title":"Example","agent":"fake",
             "turnId":"u1","status":"completed","updatedAt":42,"access":"read","location":{"kind":"local"},
             "parent":{"parentThreadId":"pt","parentTurnId":"pu"},
             "imported":{"source":"futureSource","fingerprint":"digest","previewDigest":"preview","historyOnly":true}}
            """
        let response = RecordingTransport(#"{"threads":[\#(local)]}"#)
        let threads = try await fixtureAPI(response).listThreads()
        let thread = try #require(threads.first)
        #expect(thread.location.kind == "local" && thread.location.base == nil)
        #expect(thread.path == nil && thread.accountID == nil && thread.model == nil)
        #expect(!thread.pinned && !thread.archived)
        #expect(thread.parent?.parentThreadID == "pt" && thread.parent?.parentTurnID == "pu")
        #expect(thread.imported?.historyOnly == true && thread.imported?.source == "futureSource")
        #expect(thread.imported?.fingerprint == "digest" && thread.imported?.previewDigest == "preview")
        let api = try fixtureAPI(response)
        await #expect(throws: MisoAPI.Failure.invalidResponse) { try await api.listThreads(projectID: "p1") }
        let duplicate = try fixtureAPI(RecordingTransport(#"{"threads":[\#(local),\#(local)]}"#))
        await #expect(throws: MisoAPI.Failure.invalidResponse) { try await duplicate.listThreads() }
    }

    @Test func rejectMixedIdentitiesAndNonAdvancingPages() async throws {
        let good = page(demo, older: true)
        for bad in [
            good.replacingOccurrences(of: #""turnId":"u2","approvalId""#, with: #""turnId":"u1","approvalId""#),
            good.replacingOccurrences(of: #""turnId":"u1","entryId""#, with: #""turnId":"u2","entryId""#),
            good.replacingOccurrences(
                of: #""ownerId":"d1","turnId":"u1""#, with: #""ownerId":"d2","turnId":"u1""#),
            good.replacingOccurrences(of: #""entryId":"m2""#, with: #""entryId":"m1""#),
            good.replacingOccurrences(of: #""threadId":"t1""#, with: #""threadId":"t2""#),
            good.replacingOccurrences(
                of: #""projectId":"p1","ownerId":"d2""#, with: #""projectId":"p2","ownerId":"d2""#),
            good.replacingOccurrences(of: #""entryId":"m2""#, with: #""entryId":"""#),
            history([#""kind":"future""#]).replacingOccurrences(
                of: #""turnId":"u2","questionId""#, with: #""turnId":"u1","questionId""#),
            history([#""kind":"future""#, #""kind":"compaction","state":"completed""#])
                .replacingOccurrences(of: #""entryId":"e1""#, with: #""entryId":"e0""#),
            history([#""kind":"future""#]).replacingOccurrences(
                of: #""ownerId":"d1","turnId":"u1","entryId""#, with: #""ownerId":"d2","turnId":"u1","entryId""#),
            history([#""kind":"message","role":"assistant""#]),
            page(demo),
        ] {
            let api = try fixtureAPI(RecordingTransport(bad))
            await #expect(throws: MisoAPI.Failure.invalidResponse) {
                try await api.readTranscript(id: "t1", before: 2)
            }
        }
    }

    @Test func invalidPageArgumentsFailBeforeTransport() async throws {
        let transport = RecordingTransport(page(demo))
        let api = try fixtureAPI(transport)
        for limit: UInt in [0, 101, .max] {
            await #expect(throws: MisoAPI.Failure.invalidRequest) {
                try await api.readTranscript(id: "t1", limit: limit)
            }
        }
        await #expect(throws: MisoAPI.Failure.invalidRequest) { try await api.readTranscript(id: "") }
        #expect(await transport.requests.isEmpty)
    }
}
