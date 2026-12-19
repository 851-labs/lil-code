import Foundation
import HTTPTypes
import OpenAPIRuntime

/// The caller supplies the transport. The package never discovers or starts a server.
public struct LilCodeAPI: Sendable {
    let serverURL: URL
    let transport: any ClientTransport
    var client: Client { makeClient() }

    public init(serverURL: URL, transport: any ClientTransport) {
        self.serverURL = serverURL
        self.transport = transport
    }

    func makeClient(startBody: Data? = nil) -> Client {
        Client(serverURL: serverURL, transport: WireTransport(base: transport, startBody: startBody))
    }

    public struct ServerInfo: Equatable, Sendable {
        public let deviceID: String
        public let version: UInt8
        public let capabilities: Set<String>
        public let maxRequestBytes: UInt
    }

    public enum Failure: Error, Equatable, Sendable {
        case invalidRequest
        case invalidResponse
        case transport
        case server(status: Int, code: String?, message: String?)
    }

    public func hello() async throws -> ServerInfo {
        let hello = try await Self.perform {
            try await client.serverHello(body: .json(.init())).ok.body.json
        }
        return ServerInfo(
            deviceID: hello.deviceId, version: hello.version,
            capabilities: Set(hello.capabilities), maxRequestBytes: hello.maxRequestBytes)
    }

    // Keep generated operation inputs (which can include prompts) out of public errors.
    static func perform<Value>(_ operation: () async throws -> Value) async throws -> Value {
        try Task.checkCancellation()
        do {
            return try await operation()
        } catch let error as ClientError {
            if error.underlyingError is CancellationError { throw CancellationError() }
            if let failure = error.underlyingError as? Failure { throw failure }
            throw error.response == nil ? Failure.transport : Failure.invalidResponse
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            throw Failure.invalidResponse
        }
    }
}

/// Only a prepared thread.start uses a saved body. The generated client still
/// owns routing, request headers and success decoding for every operation.
private struct WireTransport: ClientTransport {
    let base: any ClientTransport
    let startBody: Data?

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        var request = request
        var body = body
        if let startBody {
            guard operationID == Operations.ThreadStart.id else { throw LilCodeAPI.Failure.invalidRequest }
            request.headerFields[.contentLength] = String(startBody.count)
            body = HTTPBody(startBody)
        }
        let result = try await base.send(request, body: body, baseURL: baseURL, operationID: operationID)
        let status = result.0.status.code
        guard status != 200 else { return result }

        // Preserve the status even for an undocumented or non-JSON error response.
        var problem: Components.Schemas.FailureProblem?
        if let payload = result.1 {
            do {
                let bytes = try await Data(collecting: payload, upTo: 1 << 20)
                problem = try JSONDecoder().decode(Components.Schemas.Failure.self, from: bytes).error
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                problem = nil
            }
        }
        throw LilCodeAPI.Failure.server(status: status, code: problem?.code, message: problem?.message)
    }
}
