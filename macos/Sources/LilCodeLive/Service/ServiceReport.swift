import Foundation

struct ServiceReport: Decodable {
    let state: String
    let instanceId: String?
    let deviceId: String?
    let url: String?
    let version: Int?
    let started: Bool?

    static func read(_ data: Data) throws -> Self {
        guard let value = try? JSONDecoder().decode(Self.self, from: data) else {
            throw ServiceFailure.invalidResponse
        }
        return value
    }

    func endpoint(external: Bool, ensuring: Bool) throws -> ServiceEndpoint {
        guard state == (external ? "external" : "ready"), let url, let address = URL(string: url),
            let deviceId, !deviceId.isEmpty, let version
        else { throw ServiceFailure.invalidResponse }
        guard version == 1 else { throw ServiceFailure.incompatible }
        guard let port = address.port, (1...65535).contains(port) else { throw ServiceFailure.invalidResponse }
        if external {
            guard instanceId == nil, started == nil else { throw ServiceFailure.invalidResponse }
        } else {
            guard let instanceId, UUID(uuidString: instanceId)?.uuidString.lowercased() == instanceId,
                deviceId.utf8.count == 64, deviceId.allSatisfy({ $0.isASCII && $0.isHexDigit }),
                url == "http://127.0.0.1:\(port)", (started != nil) == ensuring
            else { throw ServiceFailure.invalidResponse }
        }
        return ServiceEndpoint(
            url: address, deviceID: deviceId, instanceID: instanceId, version: version, started: started ?? false)
    }
}

struct ExternalService: Encodable, Sendable {
    let url: URL
    let deviceId: String
    let token: String

    func check(ensuring: Bool, helper: ServiceHelper) async throws -> ServiceEndpoint {
        // Rust also validates numeric loopback, the expected device, protocol,
        // thread methods and read access before reporting an external server.
        guard let port = url.port, (1...65535).contains(port), url.baseURL == nil,
            let host = url.host, !deviceId.isEmpty, !token.isEmpty,
            token.utf8.allSatisfy({ (33...126).contains($0) })
        else { throw ServiceFailure.invalidRequest }
        let parts = host.split(separator: ".", omittingEmptySubsequences: false)
        let ipv4 =
            parts.count == 4 && parts.first == "127"
            && parts.allSatisfy { UInt8($0).map(String.init) == String($0) }
        let origin = "http://\(ipv4 ? host : "[::1]"):\(port)"
        guard url.absoluteString == origin || url.absoluteString == origin + "/" else {
            throw ServiceFailure.invalidRequest
        }
        let data = try await helper.invoke([ensuring ? "ensure" : "discover", "--external"], privateLine(self))
        let endpoint = try ServiceReport.read(data).endpoint(external: true, ensuring: ensuring)
        guard endpoint.url == url, endpoint.deviceID == deviceId else { throw ServiceFailure.changed }
        return endpoint
    }
}

func privateLine(_ value: some Encodable) throws -> Data {
    guard var data = try? JSONEncoder().encode(value), data.count < 16 * 1024 else {
        throw ServiceFailure.invalidRequest
    }
    data.append(0x0a)
    return data
}
