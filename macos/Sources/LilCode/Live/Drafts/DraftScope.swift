import Foundation

/// Stable identities from the authorized service, independent of port, process
/// instance and credential rotation. Never use a bearer token as an identity.
package struct DraftScope: Hashable, Codable, Sendable, CustomStringConvertible {
    package let deviceID: String
    package let clientID: String
    package let projectID: String?
    package let accountID: String
    /// Re-trusting a replacement folder at the same path must not carry
    /// private input or a pending permission from the previous directory.
    let projectBinding: String?

    package init(
        deviceID: String, clientID: String, projectID: String? = nil, accountID: String,
        projectBinding: String? = nil
    ) {
        self.deviceID = deviceID
        self.clientID = clientID
        self.projectID = projectID
        self.accountID = accountID
        self.projectBinding = projectBinding
    }

    // Opaque IDs compare byte-for-byte. Neither ':' nor the nil marker can
    // appear in a base64 field, even for IDs containing separators or paths.
    var identity: String {
        [deviceID, clientID, projectID, accountID, projectBinding]
            .map { $0.map { Data($0.utf8).base64EncodedString() } ?? "-" }
            .joined(separator: ":")
    }

    package static func == (lhs: Self, rhs: Self) -> Bool { lhs.identity == rhs.identity }
    package func hash(into hasher: inout Hasher) { hasher.combine(identity) }
    package var description: String { "DraftScope(<private>)" }
}
