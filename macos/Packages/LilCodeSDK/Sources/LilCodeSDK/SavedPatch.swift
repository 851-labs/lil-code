import Foundation

extension LilCodeAPI {
    /// A saved turn review. An unavailable review says nothing about whether
    /// the checkout changed. Omitted and truncated content must be identified.
    public struct SavedPatch: Equatable, Sendable {
        public let threadID: String
        public let turnID: String
        public let ownerID: String
        public let available: Bool
        public let omitted: Bool
        public let preexisting: [String]
        public let files: [FileChange]
    }

    public struct FileChange: Equatable, Sendable {
        public let path: String
        public let status: String
        public let patch: String
        public let truncated: Bool
    }

    /// Pass a turn ID when inspecting a selected turn. Omitting it asks the
    /// server for the latest turn's review, which can change between reads.
    public func changesDiff(threadID: String, turnID: String? = nil) async throws -> SavedPatch {
        guard !threadID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            turnID?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty != true
        else { throw Failure.invalidRequest }
        let review = try await Self.perform {
            try await client.changesDiff(body: .json(.init(threadId: threadID, turnId: turnID))).ok.body.json
        }
        guard review.threadId == threadID, turnID == nil || review.turnId == turnID,
            !review.turnId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            !review.ownerId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { throw Failure.invalidResponse }
        return SavedPatch(
            threadID: review.threadId, turnID: review.turnId, ownerID: review.ownerId,
            available: review.available, omitted: review.omitted ?? false,
            preexisting: review.preexisting,
            files: review.files.map {
                FileChange(path: $0.path, status: $0.status, patch: $0.patch, truncated: $0.truncated)
            })
    }
}
