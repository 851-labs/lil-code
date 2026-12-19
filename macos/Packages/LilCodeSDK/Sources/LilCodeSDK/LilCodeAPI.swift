import Foundation
import OpenAPIRuntime

/// The caller supplies the transport. The package never discovers or starts a server.
public struct LilCodeAPI: Sendable {
    let client: Client

    public init(serverURL: URL, transport: any ClientTransport) {
        client = Client(serverURL: serverURL, transport: transport)
    }

    public struct ServerInfo: Equatable, Sendable {
        public let deviceID: String
        public let version: UInt8
        public let capabilities: Set<String>
        public let maxRequestBytes: UInt
    }

    public func hello() async throws -> ServerInfo {
        let hello = try await client.serverHello(body: .json(.init())).ok.body.json
        return ServerInfo(
            deviceID: hello.deviceId, version: hello.version,
            capabilities: Set(hello.capabilities), maxRequestBytes: hello.maxRequestBytes)
    }
}
