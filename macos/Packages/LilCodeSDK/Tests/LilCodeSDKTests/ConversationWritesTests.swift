import Foundation
import HTTPTypes
import OpenAPIRuntime
import Testing

@testable import LilCodeSDK

private struct DropFirstReply: ClientTransport {
    let recorder: RecordingTransport

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        let response = try await recorder.send(request, body: body, baseURL: baseURL, operationID: operationID)
        if await recorder.requests.count == 1 { throw URLError(.networkConnectionLost) }
        return response
    }
}

private actor OwnerCall {
    enum Failure: Error { case disconnected }
    private(set) var attempts: [(String, Data)] = []

    func call(_ method: String, _ body: Data) async throws -> Data {
        attempts.append((method, body))
        if attempts.count == 1 { throw Failure.disconnected }
        if method == "approval.respond" { return Data(#"{"ok":true,"future":1}"#.utf8) }
        return Data("{\"threadId\":\"t\",\"turnId\":\"u\",\"extra\":true}\n".utf8)
    }
}

struct ConversationWritesTests {
    typealias Failure = LilCodeAPI.Failure
    private let reply = #"{"threadId":"18446744073709551615","turnId":"u","future":true}"#

    private func retry<Output>(
        _ request: LilCodeAPI.PreparedMutation<Output>, recorder: RecordingTransport, method: String,
        fields: [String: Any]
    ) async throws -> Output {
        await #expect(throws: Failure.transport) { try await request.send() }
        #expect(await recorder.requests.count == 1)
        let result = try await request.send()
        let calls = await recorder.requests
        try #require(calls.count == 2)
        let bytes = try #require(calls[0].body)
        #expect(calls[1].body == bytes)
        for call in calls {
            #expect(call.request.method == .post)
            #expect(call.request.path == "/v1/\(method)")
            #expect(call.request.headerFields[.contentLength] == String(bytes.count))
        }
        let json = try #require(try JSONSerialization.jsonObject(with: bytes) as? NSDictionary)
        #expect(json == fields as NSDictionary)
        #expect(json["requestId"] as? String == request.requestID)
        return result
    }

    @Test func explicitStartBindsProjectWorktreeAndAccount() async throws {
        let recorder = RecordingTransport(reply)
        let api = try fixtureAPI(DropFirstReply(recorder: recorder))
        let prompt = "  Check café ☕\n"
        let request = try api.prepareThreadStart(
            requestID: "r", projectID: "p", prompt: prompt, location: .newWorktree(base: "topic/demo"),
            agent: "codex", accountID: "work", model: "example", effort: "high", access: .edit)
        let result = try await retry(
            request, recorder: recorder, method: "thread.start",
            fields: [
                "requestId": "r", "projectId": "p", "prompt": prompt, "agent": "codex", "accountId": "work",
                "location": ["kind": "newWorktree", "base": "topic/demo"], "model": "example",
                "effort": "high", "access": "edit",
            ])
        #expect(result.threadID == String(UInt64.max) && result.turnID == "u")
        let resumed = try api.prepareThreadStart(
            requestID: "r", projectID: "p", prompt: prompt, location: .newWorktree(base: "topic/demo"),
            agent: "codex", accountID: "work", model: "example", effort: "high", access: .edit)
        _ = try await resumed.send()
        let attempts = await recorder.requests
        #expect(attempts.count == 3 && attempts[0].body == attempts[2].body)
    }

    @Test func localStartOmitsUnsetOptions() async throws {
        let recorder = RecordingTransport(reply)
        let api = try fixtureAPI(DropFirstReply(recorder: recorder))
        let request = try api.prepareThreadStart(projectID: "p", prompt: "wait", agent: "fake")
        _ = try await retry(
            request, recorder: recorder, method: "thread.start",
            fields: [
                "requestId": request.requestID, "projectId": "p", "prompt": "wait",
                "agent": "fake", "location": ["kind": "local"], "access": "read",
            ])
    }

    @Test func followupPreservesServerIDAndAttachmentOrder() async throws {
        let recorder = RecordingTransport(reply)
        let api = try fixtureAPI(DropFirstReply(recorder: recorder))
        let thread = String(UInt64.max)
        let ids = [String(repeating: "f", count: 64), String(repeating: "0", count: 64)]
        let request = try api.prepareTurnStart(threadID: thread, prompt: "next", attachmentIDs: ids)
        let result = try await retry(
            request, recorder: recorder, method: "turn.start",
            fields: [
                "requestId": request.requestID, "threadId": thread, "prompt": "next", "attachmentIds": ids,
            ])
        #expect(result.threadID == thread && result.turnID == "u")
        #expect(try api.prepareTurnStart(threadID: thread, prompt: "next").requestID != request.requestID)
    }

    @Test(arguments: [LilCodeAPI.ApprovalDecision.allowOnce, .deny])
    func answerBindsOneApproval(_ decision: LilCodeAPI.ApprovalDecision) async throws {
        let recorder = RecordingTransport(#"{"ok":true,"future":1}"#)
        let api = try fixtureAPI(DropFirstReply(recorder: recorder))
        let request = try api.prepareApprovalResponse(
            requestID: "r", threadID: "t", turnID: "u", approvalID: "a", decision: decision)
        try await retry(
            request, recorder: recorder, method: "approval.respond",
            fields: [
                "requestId": "r", "threadId": "t", "turnId": "u", "approvalId": "a",
                "decision": decision.rawValue,
            ])
    }

    @Test(arguments: [LilCodeAPI.ApprovalDecision.allowOnce, .deny])
    func nativeDecisionKeepsItsExactBytesAndNeverUsesTheScopedTransport(_ decision: LilCodeAPI.ApprovalDecision)
        async throws
    {
        let recorder = RecordingTransport(#"{"ok":true}"#)
        let api = try fixtureAPI(recorder)
        let request = try api.prepareApprovalResponse(
            requestID: "r", threadID: "t", turnID: "u", approvalID: "a", decision: decision)
        let owner = OwnerCall()
        await #expect(throws: OwnerCall.Failure.disconnected) {
            try await request.sendNativeApproval { try await owner.call("approval.respond", $0) }
        }
        try await request.sendNativeApproval { try await owner.call("approval.respond", $0) }
        let attempts = await owner.attempts
        try #require(attempts.count == 2)
        #expect(attempts[0].1 == attempts[1].1)
        let sent = try JSONDecoder().decode([String: String].self, from: attempts[0].1)
        #expect(
            sent == [
                "requestId": "r", "threadId": "t", "turnId": "u", "approvalId": "a", "decision": decision.rawValue,
            ])
        await #expect(throws: Failure.invalidResponse) {
            try await request.sendNativeApproval { _ in Data(#"{"ok":false}"#.utf8) }
        }
        let stop = try api.prepareTurnCancel(threadID: "t", turnID: "u")
        await #expect(throws: Failure.invalidRequest) {
            try await stop.sendNativeApproval { try await owner.call("approval.respond", $0) }
        }
        #expect(await owner.attempts.count == 2)
        #expect(await recorder.requests.isEmpty)
    }

    @Test func stopBindsOneTurn() async throws {
        let recorder = RecordingTransport(#"{"ok":true}"#)
        let api = try fixtureAPI(DropFirstReply(recorder: recorder))
        let request = try api.prepareTurnCancel(requestID: "r", threadID: "t", turnID: "u")
        try await retry(
            request, recorder: recorder, method: "turn.cancel",
            fields: ["requestId": "r", "threadId": "t", "turnId": "u"])
    }

    @Test func unconfirmedOrStaleDecisionsNeverSucceed() async throws {
        let rejection = RecordingTransport(
            #"{"error":{"code":"stale_approval","message":"Already answered"}}"#, status: .conflict)
        let api = try fixtureAPI(rejection)
        let request = try api.prepareApprovalResponse(
            threadID: "t", turnID: "u", approvalID: "a", decision: .allowOnce)
        await #expect(throws: Failure.server(status: 409, code: "stale_approval", message: "Already answered")) {
            try await request.send()
        }
        #expect(await rejection.requests.count == 1)
        let unconfirmed = try fixtureAPI(RecordingTransport(#"{"ok":false}"#))
        await #expect(throws: Failure.invalidResponse) {
            try await unconfirmed.prepareApprovalResponse(
                threadID: "t", turnID: "u", approvalID: "a", decision: .deny
            ).send()
        }
        await #expect(throws: Failure.invalidResponse) {
            try await unconfirmed.prepareTurnCancel(threadID: "t", turnID: "u").send()
        }
    }

    @Test func invalidInputsNeverReachTheTransport() async throws {
        let recorder = RecordingTransport(reply)
        let api = try fixtureAPI(recorder)
        #expect(throws: Failure.invalidRequest) {
            try api.prepareThreadStart(projectID: "p", prompt: "hi", agent: "codex")
        }
        #expect(throws: Failure.invalidRequest) {
            try api.prepareThreadStart(projectID: "p", prompt: "hi", agent: "codex", accountID: " ")
        }
        #expect(throws: Failure.invalidRequest) {
            try api.prepareThreadStart(projectID: "p", prompt: "hi", agent: "codex", accountID: "w", effort: "x")
        }
        for base in ["", "-b", "a..b", "bad ref", String(repeating: "a", count: 1025)] {
            #expect(throws: Failure.invalidRequest) {
                try api.prepareThreadStart(
                    projectID: "p", prompt: "hi", location: .newWorktree(base: base), agent: "fake")
            }
        }
        #expect(throws: Failure.invalidRequest) {
            try api.prepareTurnStart(threadID: "t", prompt: String(repeating: "é", count: 65_537))
        }
        let id = String(repeating: "f", count: 64)
        for ids in [["bad"], [id.uppercased()], [id, id], Array(repeating: id, count: 5)] {
            #expect(throws: Failure.invalidRequest) {
                try api.prepareTurnStart(threadID: "t", prompt: "hi", attachmentIDs: ids)
            }
        }
        #expect(throws: Failure.invalidRequest) {
            try api.prepareTurnCancel(requestID: String(repeating: "é", count: 65), threadID: "t", turnID: "u")
        }
        #expect(throws: Failure.invalidRequest) {
            try api.prepareApprovalResponse(threadID: "t", turnID: "u", approvalID: " ", decision: .allowOnce)
        }
        #expect(await recorder.requests.isEmpty)
    }

    @Test func mismatchedAndEmptyReceiptsAreRejected() async throws {
        let api = try fixtureAPI(RecordingTransport(reply))
        await #expect(throws: Failure.invalidResponse) {
            try await api.prepareTurnStart(threadID: "other", prompt: "hi").send()
        }
        let invalid = try fixtureAPI(RecordingTransport(#"{"threadId":"t","turnId":""}"#))
        await #expect(throws: Failure.invalidResponse) {
            try await invalid.prepareThreadStart(projectID: "p", prompt: "hi", agent: "fake").send()
        }
    }

    @Test func nativeStartsUseOnlyTheExplicitOwnerCall() async throws {
        let recorder = RecordingTransport(reply)
        let api = try fixtureAPI(recorder)
        let start = try api.prepareThreadStart(projectID: "p", prompt: "one", agent: "codex", accountID: "w")
        let turn = try api.prepareTurnStart(threadID: "t", prompt: "next")
        for (request, method) in [(start, "thread.start"), (turn, "turn.start")] {
            let owner = OwnerCall()
            await #expect(throws: OwnerCall.Failure.disconnected) { try await request.sendNative(via: owner.call) }
            let result = try await request.sendNative(via: owner.call)
            #expect(result.threadID == "t" && result.turnID == "u")
            let attempts = await owner.attempts
            try #require(attempts.count == 2)
            #expect(attempts[0].0 == method && attempts[1].0 == method)
            #expect(attempts[0].1 == attempts[1].1)
            let json = try #require(try JSONSerialization.jsonObject(with: attempts[0].1) as? NSDictionary)
            #expect(json["requestId"] as? String == request.requestID)
            await #expect(throws: CancellationError.self) {
                try await request.sendNative { _, _ in throw CancellationError() }
            }
            await #expect(throws: Failure.invalidResponse) {
                try await request.sendNative { _, _ in Data("{}".utf8) }
            }
        }
        await #expect(throws: Failure.invalidResponse) {
            try await turn.sendNative { _, _ in Data(self.reply.utf8) }
        }
        #expect(await recorder.requests.isEmpty)
    }

    @Test func subscriptionIntentIsExplicitAndStableAcrossOwnerRetries() async throws {
        let recorder = RecordingTransport(reply)
        let api = try fixtureAPI(recorder)
        for agent in ["codex", "claude"] {
            for location: LilCodeAPI.ThreadLocation in [.local, .newWorktree(base: "main")] {
                let request = try api.prepareThreadStart(
                    projectID: "p", prompt: "test", location: location, agent: agent,
                    accountID: "a", access: .edit, subscriptionMode: .project)
                let owner = OwnerCall()
                await #expect(throws: OwnerCall.Failure.disconnected) {
                    try await request.sendNative(via: owner.call)
                }
                _ = try await request.sendNative(via: owner.call)
                let attempts = await owner.attempts
                try #require(attempts.count == 2)
                #expect(attempts[0].1 == attempts[1].1)
                let data = try #require(try JSONSerialization.jsonObject(with: attempts[0].1) as? NSDictionary)
                #expect(data["subscriptionMode"] as? String == "project")
                #expect(data["accountId"] as? String == "a")
                #expect(data["agent"] as? String == agent)
                #expect(data["access"] as? String == "edit")
                _ = try api.prepareThreadStart(json: attempts[0].1)
            }
        }
        for agent in ["fake", "opencode", "other"] {
            #expect(throws: Failure.invalidRequest) {
                try api.prepareThreadStart(
                    projectID: "p", prompt: "test", agent: agent,
                    accountID: "a", access: .edit, subscriptionMode: .project)
            }
        }
        #expect(throws: Failure.invalidRequest) {
            try api.prepareThreadStart(
                projectID: "p", prompt: "test", agent: "codex",
                accountID: "a", subscriptionMode: .project)
        }
        #expect(throws: Failure.invalidRequest) {
            try api.prepareThreadStart(
                projectID: "p", prompt: "test", agent: "codex",
                accountID: "a", access: .edit, subscriptionMode: .chat)
        }
        #expect(throws: Failure.invalidRequest) {
            try api.prepareThreadStart(
                projectID: "p", prompt: "test", location: .newWorktree(base: "HEAD"),
                agent: "claude", accountID: "a", subscriptionMode: .chat)
        }
        #expect(await recorder.requests.isEmpty)
    }

    @Test func implicitNativeStartsRequireSupportedReadOnlyLocalSessions() async throws {
        let api = try fixtureAPI(RecordingTransport(reply))
        let owner = OwnerCall()
        for request in [
            try api.prepareThreadStart(projectID: "p", prompt: "hi", agent: "fake"),
            try api.prepareThreadStart(projectID: "p", prompt: "hi", agent: "opencode", accountID: "w"),
            try api.prepareThreadStart(
                projectID: "p", prompt: "hi", agent: "claude", accountID: "w", access: .edit),
            try api.prepareThreadStart(
                projectID: "p", prompt: "hi", location: .newWorktree(base: "HEAD"), agent: "codex", accountID: "w"),
        ] {
            await #expect(throws: Failure.invalidRequest) { try await request.sendNative(via: owner.call) }
        }
        #expect(await owner.attempts.isEmpty)
    }

    @Test func cancellationAndScopeDenialDoNotOpenAnotherRoute() async throws {
        let recorder = RecordingTransport(
            #"{"error":{"code":"forbidden","message":"Denied"}}"#, status: .forbidden)
        let request = try fixtureAPI(recorder).prepareThreadStart(
            projectID: "p", prompt: "hi", agent: "claude", accountID: "native")
        let owner = OwnerCall()
        let cancelled = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await request.sendNative(via: owner.call)
        }
        await #expect(throws: CancellationError.self) { try await cancelled.value }
        #expect(await owner.attempts.isEmpty)
        #expect(await recorder.requests.isEmpty)
        await #expect(throws: Failure.server(status: 403, code: "forbidden", message: "Denied")) {
            try await request.send()
        }
        #expect(await recorder.requests.count == 1)
    }
}
