import Foundation
import HTTPTypes
import OpenAPIRuntime
import Testing

@testable import MisoSDK

struct OperationCase: Sendable, CustomStringConvertible {
    let route: String
    let id: String
    let sample: String
    let response: String
    let invoke: @Sendable (Client, Data) async throws -> Data
    var description: String { route }

    static func roundTrip<Value: Codable>(_ type: Value.Type, _ fixture: String) throws {
        let bytes = Data(fixture.utf8)
        let value = try JSONDecoder().decode(type, from: bytes)
        #expect(try object(JSONEncoder().encode(value)) == object(bytes))
    }

    init<Input: Decodable & Sendable, Output: Encodable & Sendable>(
        _ route: String, _ id: String, _: Input.Type, _ sample: String, _ response: String,
        request: @escaping @Sendable (Client, Input) async throws -> Output
    ) {
        self.route = route
        self.id = id
        self.sample = sample
        self.response = response
        invoke = { client, data in
            let input = try JSONDecoder().decode(Input.self, from: data)
            return try JSONEncoder().encode(try await request(client, input))
        }
    }
}

/// A caller-supplied transport records what the generated client would put
/// on the wire. There is no socket, keychain or built-in HTTP adapter here.
actor RecordingTransport: ClientTransport {
    struct Recorded: Sendable {
        let operation: String
        let request: HTTPRequest
        let body: Data?
    }

    private(set) var requests: [Recorded] = []
    let status: HTTPResponse.Status
    let reply: String
    let contentType: String

    init(_ reply: String, status: HTTPResponse.Status = .ok, contentType: String = "application/json") {
        self.status = status
        self.reply = reply
        self.contentType = contentType
    }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        var bytes: Data?
        if let body { bytes = try await Data(collecting: body, upTo: 1 << 20) }
        requests.append(Recorded(operation: operationID, request: request, body: bytes))
        return (HTTPResponse(status: status, headerFields: [.contentType: contentType]), HTTPBody(reply))
    }
}

func fixtureAPI(_ transport: any ClientTransport) throws -> MisoAPI {
    let endpoint = try #require(URL(string: "https://example.invalid"))
    return MisoAPI(serverURL: endpoint, transport: transport)
}

private func object(_ data: Data) throws -> NSDictionary {
    let parsed = try JSONSerialization.jsonObject(with: data)
    return try #require(parsed as? NSDictionary)
}

struct OperationTests {
    private static let export: Result<[String: Data]?, any Error> = Result {
        guard let path = ProcessInfo.processInfo.environment["MISO_OPENAPI"] else { return nil }
        let doc = try object(Data(contentsOf: URL(fileURLWithPath: path)))
        let paths = try #require(doc["paths"] as? [String: NSDictionary])
        var examples: [String: Data] = [:]
        for (route, item) in paths {
            guard let post = item["post"] as? NSDictionary else { continue }
            let body = try #require(post["requestBody"] as? NSDictionary)
            let content = try #require(body["content"] as? NSDictionary)
            let json = try #require(content["application/json"] as? NSDictionary)
            examples[route] = try JSONSerialization.data(withJSONObject: try #require(json["example"]))
        }
        return examples
    }

    private func input(_ operation: OperationCase) throws -> Data {
        guard let examples = try Self.export.get() else { return Data(operation.sample.utf8) }
        return try #require(examples[operation.route])
    }

    @Test func catalog() throws {
        let routes = Set(OperationCase.all.map(\.route))
        #expect(routes.count == 106)
        #expect(Set(OperationCase.all.map(\.id)).count == routes.count)
        if let examples = try Self.export.get() {
            #expect(Set(examples.keys) == routes)
        }
    }

    @Test(arguments: OperationCase.all)
    func generatedRequests(_ operation: OperationCase) async throws {
        let transport = RecordingTransport(operation.response)
        let client = try fixtureAPI(transport).client
        let bytes = try input(operation)
        let result = try await operation.invoke(client, bytes)
        let calls = await transport.requests
        try #require(calls.count == 1)
        let call = calls[0]
        #expect(call.operation == operation.id)
        #expect(call.request.method == .post)
        #expect(call.request.path == operation.route)
        #expect(call.request.headerFields[.authorization] == nil)
        let sent = try #require(call.body)
        #expect(try object(sent) == object(bytes))
        #expect(try object(result) == object(Data(operation.response.utf8)))
    }

    @Test(arguments: OperationCase.all)
    func closedRequestsAndOpenReplies(_ operation: OperationCase) async throws {
        func withExtraField(_ sample: String) throws -> Data {
            var fields = try #require(try object(Data(sample.utf8)) as? [String: Any])
            fields["futureField"] = true
            return try JSONSerialization.data(withJSONObject: fields)
        }
        let response = try withExtraField(operation.response)
        let transport = RecordingTransport(String(decoding: response, as: UTF8.self))
        let client = try fixtureAPI(transport).client
        let original = Data(operation.sample.utf8)
        let invalid = try withExtraField(operation.sample)
        await #expect(throws: DecodingError.self) { try await operation.invoke(client, invalid) }
        #expect(await transport.requests.isEmpty)
        let result = try await operation.invoke(client, original)
        #expect(try object(result) == object(Data(operation.response.utf8)))
    }

    @Test func populatedOptionalReferencesSurviveGeneration() throws {
        try OperationCase.checkReferences()
    }

    @Test func eventStreamUsesTheSeparateGetRoute() async throws {
        let payload = "event: reset\ndata: {\"type\":\"reset\"}\n\n"
        let transport = RecordingTransport(payload, contentType: "text/event-stream")
        let api = try fixtureAPI(transport)
        let stream = try await api.client.events(query: .init(after: "start")).ok.body.textEventStream
        let received = try await Data(collecting: stream, upTo: 1024)
        #expect(received == Data(payload.utf8))
        let call = try #require(await transport.requests.first)
        #expect(call.operation == "events")
        #expect(call.request.method == .get)
        #expect(call.request.path == "/v1/events?after=start")
        #expect(call.body == nil)
    }

    @Test func discoveryUsesOnlyThePublicValueType() async throws {
        let transport = RecordingTransport(
            #"{"version":1,"deviceId":"sample","capabilities":["turnSteer","future"],"maxRequestBytes":4096}"#)
        let result = try await fixtureAPI(transport).hello()
        #expect(result.deviceID == "sample" && result.version == 1)
        #expect(result.maxRequestBytes == 4096)
        #expect(result.capabilities == ["turnSteer", "future"])
    }
}
