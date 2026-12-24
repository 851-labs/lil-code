import CryptoKit
import Foundation

/// Scope and account selection participate in the durable request ID. An
/// uncertain client.issue can then recover the same bearer after a restart.
struct ServiceGrant: Hashable, Encodable, Sendable {
    let projectId: String?
    let accountId: String?
    let scopes: [String]

    init(projectID: String?, accountID: String?, scopes: [String]) throws {
        let permissions = Set(scopes)
        let organizer = permissions == ["read", "organize"]
        guard permissions.contains("read"), organizer || permissions.isSubset(of: ["read", "run", "approve"]),
            projectID?.isEmpty != true, accountID?.isEmpty != true,
            accountID == nil || permissions.contains("run"), !organizer || (projectID == nil && accountID == nil)
        else { throw ServiceFailure.invalidRequest }
        if projectID == nil {
            // An account may run a conversation without a checkout. Never
            // grant unscoped execution or project approvals in that case.
            let allowed: Set<String> = accountID == nil ? ["read"] : ["read", "run"]
            guard permissions == allowed || organizer else { throw ServiceFailure.invalidRequest }
        }
        self.projectId = projectID
        self.accountId = accountID
        self.scopes = permissions.sorted()
    }

    func body(deviceID: String) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        let fingerprint = try SHA256.hash(data: Data(deviceID.utf8) + encoder.encode(self)).hex
        let request = Issue(
            requestId: "mac-grant-v1-" + fingerprint, projectId: projectId, accountId: accountId, scopes: scopes)
        return try encoder.encode(request)
    }

    func session(_ response: Data, endpoint: ServiceEndpoint) throws -> ServiceSession {
        guard let grant = try? JSONDecoder().decode(Issued.self, from: response),
            !grant.clientId.isEmpty, grant.clientId != "owner", !grant.token.isEmpty,
            grant.token.utf8.allSatisfy({ (33...126).contains($0) }), !grant.clientId.contains(grant.token)
        else { throw ServiceFailure.invalidResponse }
        return ServiceSession(endpoint: endpoint, token: grant.token, clientID: grant.clientId)
    }

    private struct Issue: Encodable {
        let requestId: String
        let projectId: String?
        let accountId: String?
        let scopes: [String]
    }

    private struct Issued: Decodable {
        let clientId: String
        let token: String
    }
}
