import Foundation

/// Stable identities from the authorized service, independent of port, process
/// instance and credential rotation. Never use a bearer token as an identity.
package struct DraftScope: Hashable, Codable, Sendable, CustomStringConvertible {
    package let deviceID: String
    package let clientID: String
    package let projectID: String
    package let accountID: String?
    private let subscriptionProject: Bool?

    package init(
        deviceID: String, clientID: String, projectID: String, accountID: String? = nil,
        subscriptionProject: Bool = false
    ) {
        self.deviceID = deviceID
        self.clientID = clientID
        self.projectID = projectID
        self.accountID = accountID
        self.subscriptionProject = subscriptionProject ? true : nil
    }

    // Opaque IDs compare byte-for-byte. Neither ':' nor the nil marker can
    // appear in a base64 field, even for IDs containing separators or paths.
    var identity: String {
        [deviceID, clientID, projectID, accountID]
            .map { $0.map { Data($0.utf8).base64EncodedString() } ?? "-" }
            .joined(separator: ":") + (subscriptionProject == true ? ":project" : "")
    }

    package static func == (lhs: Self, rhs: Self) -> Bool { lhs.identity == rhs.identity }
    package func hash(into hasher: inout Hasher) { hasher.combine(identity) }
    package var description: String { "DraftScope(<private>)" }
}

package struct SavedDraft: Codable, Equatable, Sendable, CustomStringConvertible {
    package enum Location: String, Codable, Sendable { case local, newWorktree }
    package enum Access: String, Codable, Sendable { case read, edit }

    package var text: String
    package var location: Location
    package var access: Access
    package var baseBranch: String
    /// An unconfirmed submission must be reconciled before any explicit retry.
    package var requestID: String?
    // Keep a pre-upgrade Local Chat request byte-identical, even when
    // reconnecting to a newer server that understands explicit chat.
    var explicitChat: Bool?

    package init(
        text: String = "", location: Location = .local, access: Access = .read, baseBranch: String = "main",
        requestID: String? = nil
    ) {
        self.text = text
        self.location = location
        self.access = access
        self.baseBranch = baseBranch
        self.requestID = requestID
    }

    // A visually identical Unicode edit can change the submitted UTF-8 bytes.
    package static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.location == rhs.location && lhs.access == rhs.access
            && lhs.explicitChat == rhs.explicitChat
            && lhs.text.utf8.elementsEqual(rhs.text.utf8)
            && lhs.baseBranch.utf8.elementsEqual(rhs.baseBranch.utf8)
            && lhs.requestID.map { Data($0.utf8) } == rhs.requestID.map { Data($0.utf8) }
    }

    package var description: String { "SavedDraft(<private>)" }
}

package struct SavedWindow: Codable, Equatable, Sendable, Identifiable, CustomStringConvertible {
    package let id: UUID
    package var selected: String?
    package var fresh: SavedDraft
    package var threads: [String: SavedDraft]

    package init(
        id: UUID = UUID(), selected: String? = nil, fresh: SavedDraft = .init(),
        threads: [String: SavedDraft] = [:]
    ) {
        self.id = id
        self.selected = selected
        self.fresh = fresh
        self.threads = threads
    }

    /// Clear only the submitted copy. A late receipt cannot consume a new edit
    /// or a different request, even when the selection has since changed.
    @discardableResult
    package mutating func acknowledge(_ submitted: SavedDraft, threadID: String?) -> Bool {
        let current = threadID.map { threads[$0] } ?? fresh
        guard var current, current == submitted else { return false }
        current.text = ""
        current.requestID = nil
        current.explicitChat = nil
        if let threadID {
            threads[threadID] = current
        } else {
            fresh = current
        }
        return true
    }

    package var description: String { "SavedWindow(<private>)" }
}
