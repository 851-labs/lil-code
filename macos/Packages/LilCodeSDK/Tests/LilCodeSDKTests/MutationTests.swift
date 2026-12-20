import Foundation
import HTTPTypes
import OpenAPIRuntime
import Testing

@testable import LilCodeSDK

private actor LostFirstReply: ClientTransport {
    enum Loss: Error { case disconnected }
    let recorder: RecordingTransport
    private var loseReply = true

    init(recorder: RecordingTransport) { self.recorder = recorder }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        let result = try await recorder.send(request, body: body, baseURL: baseURL, operationID: operationID)
        if loseReply {
            loseReply = false
            throw Loss.disconnected
        }
        return result
    }
}

struct MutationTests {
    typealias Failure = LilCodeAPI.Failure
    typealias Effort = LilCodeAPI.PreparedStart.Effort

    private let receipt = #"{"threadId":"18446744073709551615","turnId":"one","newField":true}"#

    private func body(extra: String = "") -> Data {
        Data(
            """
            { "prompt" : "Summarize café notes", "accountId": "a", "requestId" : "r-1"\(extra) }

            """.utf8)
    }

    @Test func explicitRetryUsesTheSameBytesAfterALostReply() async throws {
        let recorder = RecordingTransport(receipt)
        let api = try fixtureAPI(LostFirstReply(recorder: recorder))
        let original = body(extra: #", "effort" : null, "attachmentIds": [], "location": {"kind":"local"}"#)
        let start = try api.prepareThreadStart(json: original)
        #expect(start.requestID == "r-1" && start.effort == .null)
        await #expect(throws: Failure.transport) { try await start.send() }
        #expect(await recorder.requests.count == 1)

        let result = try await start.send()
        #expect(result.threadID == String(UInt64.max) && result.turnID == "one")
        let calls = await recorder.requests
        #expect(calls.count == 2)
        for call in calls {
            #expect(call.operation == "threadStart" && call.request.path == "/v1/thread.start")
            #expect(call.request.method == .post)
            #expect(call.request.headerFields[.contentLength] == String(original.count))
            #expect(call.body == original)
        }
    }

    @Test func missingNullAndValueStayDistinct() async throws {
        let cases: [(String, Effort)] = [
            ("", .omitted), (#","effort":null"#, .null), (#","effort":"high""#, .value("high")),
            (#","access":"read","projectId":"p","model":null"#, .omitted),
            (#","access":"none","projectId":null"#, .omitted),
        ]
        let recorder = RecordingTransport(receipt)
        let api = try fixtureAPI(recorder)
        for (extra, effort) in cases {
            let bytes = body(extra: extra)
            let start = try api.prepareThreadStart(json: bytes)
            #expect(start.effort == effort)
            _ = try await start.send()
            #expect(await recorder.requests.last?.body == bytes)
        }
    }

    @Test func invalidWritesNeverReachTransport() async throws {
        let recorder = RecordingTransport(receipt)
        let api = try fixtureAPI(recorder)
        for field in [
            #""effort":"unknown""#, #""effort":true"#, #""access":"owner""#, #""access":null"#,
            #""location":null"#, #""location":{"kind":"remote"}"#, #""location":{"kind":"local","new":1}"#,
            #""attachmentIds":null"#, #""attachmentIds":["a","a"]"#, #""attachmentIds":["a","b","c","d","e"]"#,
            #""subscriptionMode":"project""#, #""access":"read""#, #""access":"edit""#,
            #""projectId":" ""#, #""projectId":"p","location":{"kind":"newWorktree","base":"main"}"#,
            #""projectId":"p","access":"edit","location":{"kind":"newWorktree","base":"-b"}"#,
            #""attachmentIds":["\#(String(repeating: "a", count: 64))"]"#,
            #""future":true"#,
        ] {
            #expect(throws: Failure.invalidRequest) { try api.prepareThreadStart(json: body(extra: ", " + field)) }
        }
        for raw in [
            "{}", #"{"accountId":"a","prompt":"hi"}"#,
            #"{"projectId":"p","requestId":"r","prompt":"hi"}"#,
            #"{"accountId":" ","requestId":"r","prompt":"hi"}"#,
            #"{"accountId":null,"requestId":"r","prompt":"hi"}"#,
            #"{"accountId":"a","requestId":"r","prompt":" "}"#,
            #"{"accountId":"a","requestId":"","prompt":"hi"}"#,
            #"{"accountId":"a","requestId":"r","prompt":"\#(String(repeating: "é",count:65_537))"}"#,
        ] {
            #expect(throws: Failure.invalidRequest) { try api.prepareThreadStart(json: Data(raw.utf8)) }
        }
        let utf16 = try #require(String(decoding: body(), as: UTF8.self).data(using: .utf16))
        #expect(throws: Failure.invalidRequest) { try api.prepareThreadStart(json: utf16) }
        #expect(await recorder.requests.isEmpty)
    }

    @Test func conflictDoesNotTriggerAutomaticResubmission() async throws {
        let conflict = #"{"error":{"code":"request_conflict","message":"Input changed"}}"#
        let recorder = RecordingTransport(conflict, status: .conflict)
        let start = try fixtureAPI(recorder).prepareThreadStart(json: body())
        await #expect(throws: Failure.server(status: 409, code: "request_conflict", message: "Input changed")) {
            try await start.send()
        }
        #expect(await recorder.requests.count == 1)
    }
}
