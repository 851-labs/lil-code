import Foundation
import LilCodeSDK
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
            {"threadId":"t1","ownerId":"d1","turnId":"u1","itemId":"m1","position":1,"role":"user","text":"ask",
             "attachments":[{"attachmentId":"f1","projectId":"p1","ownerId":"d2","name":"note.txt",
                             "mediaType":"text/plain","byteLength":42}]},
            {"threadId":"t1","ownerId":"d1","turnId":"u1","itemId":"m2","position":2,"role":"tool","text":"approved"},
            {"threadId":"t1","ownerId":"d1","turnId":"u1","itemId":"m3","position":3,"role":"assistant","text":"Done."}
            """
            : """
            {"threadId":"t1","ownerId":"d1","turnId":"u2","itemId":"m4","position":1,"role":"user","text":"ask"}
            """
        return """
            {"seq":9223372036854775807,"before":\(older ? "null" : "2"),"futureSnapshot":{},
             "thread":\(head),
             "turns":[{"threadId":"t1","ownerId":"d1","turnId":"\(turn)","number":\(older ? 1 : 2),
                       "status":"\(status)","access":"\(older ? "none" : "read")","error":null,"futureTurn":[2]}],
             "items":[\(contents)],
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
        await #expect(throws: LilCodeAPI.Failure.invalidResponse) { try await list.listThreads(projectID: "p") }
        let page = """
            {"seq":1,"thread":\(thread),"turns":[{"threadId":"t1","ownerId":"d1","turnId":"u1",
                "number":1,"access":"none","status":"completed"}],"items":[],"pending":[]}
            """
        let transcript = try await fixtureAPI(RecordingTransport(page)).readTranscript(id: "t1")
        #expect(transcript.thread == record)
        #expect(transcript.turns.first?.access == "none")
    }

    @Test func olderPagesKeepTheHeadApprovalAndPublicToolOutput() async throws {
        let newest = try await fixtureAPI(RecordingTransport(page(demo))).readTranscript(id: "t1", limit: 1)
        #expect(newest.sequence == Int64.max && newest.before == 2)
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
        #expect(older.items.map(\.itemID) == ["m1", "m2", "m3"])
        #expect(older.items.map(\.position) == [1, 2, 3])
        #expect(older.items.map(\.role) == ["user", "tool", "assistant"])
        #expect(older.items.map(\.text) == ["ask", "approved", "Done."])
        let file = try #require(older.items.first?.attachments.first)
        #expect(file.attachmentID == "f1" && file.ownerID == "d2" && file.projectID == "p1")
        #expect(file.mediaType == "text/plain" && file.byteLength == 42 && file.name == "note.txt")
        let call = try #require(await transport.requests.first)
        #expect(call.request.path == "/v1/thread.read")
        let body = try JSONSerialization.jsonObject(with: #require(call.body)) as? NSDictionary
        #expect(body == ["threadId": "t1", "before": 2, "limit": 1] as NSDictionary)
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
        await #expect(throws: LilCodeAPI.Failure.invalidResponse) { try await api.listThreads(projectID: "p1") }
        let duplicate = try fixtureAPI(RecordingTransport(#"{"threads":[\#(local),\#(local)]}"#))
        await #expect(throws: LilCodeAPI.Failure.invalidResponse) { try await duplicate.listThreads() }
    }

    @Test func rejectMixedIdentitiesAndNonAdvancingPages() async throws {
        let good = page(demo, older: true)
        for bad in [
            good.replacingOccurrences(of: #""turnId":"u2","approvalId""#, with: #""turnId":"u1","approvalId""#),
            good.replacingOccurrences(of: #""turnId":"u1","itemId""#, with: #""turnId":"u2","itemId""#),
            good.replacingOccurrences(
                of: #""ownerId":"d1","turnId":"u1""#, with: #""ownerId":"d2","turnId":"u1""#),
            good.replacingOccurrences(of: #""itemId":"m2""#, with: #""itemId":"m1""#),
            good.replacingOccurrences(of: #""threadId":"t1""#, with: #""threadId":"t2""#),
            page(demo),
        ] {
            let api = try fixtureAPI(RecordingTransport(bad))
            await #expect(throws: LilCodeAPI.Failure.invalidResponse) {
                try await api.readTranscript(id: "t1", before: 2)
            }
        }
    }

    @Test func invalidPageArgumentsFailBeforeTransport() async throws {
        let transport = RecordingTransport(page(demo))
        let api = try fixtureAPI(transport)
        for limit: UInt in [0, 101, .max] {
            await #expect(throws: LilCodeAPI.Failure.invalidRequest) {
                try await api.readTranscript(id: "t1", limit: limit)
            }
        }
        await #expect(throws: LilCodeAPI.Failure.invalidRequest) { try await api.readTranscript(id: "") }
        #expect(await transport.requests.isEmpty)
    }
}
