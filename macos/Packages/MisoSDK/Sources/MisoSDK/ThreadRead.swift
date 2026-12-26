import Foundation

extension MisoAPI {
    public struct ThreadSummary: Equatable, Sendable {
        public enum Status: String, Sendable {
            case running, waiting, stopping, completed, failed, cancelled, interrupted
        }

        public let threadID: String
        public let turnID: String
        public let title: String
        public let updatedAt: UInt64
        public let status: String
        public let effort: String?
        public let access: String
        public let cursor: String
        public let sequence: Int64
        public let before: UInt64?

        /// Unknown values stay available for display without implying that a thread is idle.
        public var knownStatus: Status? { Status(rawValue: status) }
    }

    public func readThread(id: String, before: UInt64? = nil, limit: UInt? = nil) async throws -> ThreadSummary {
        guard !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            limit.map({ (1...100).contains($0) }) ?? true
        else { throw Failure.invalidRequest }
        let page = try await Self.perform {
            try await client.threadRead(body: .json(.init(before: before, limit: limit, threadId: id))).ok.body
                .json
        }
        let thread = page.thread
        guard thread.threadId == id, Self.hasReadIDs(thread.turnId, page.cursor) else {
            throw Failure.invalidResponse
        }
        return ThreadSummary(
            threadID: thread.threadId, turnID: thread.turnId, title: thread.title, updatedAt: thread.updatedAt,
            status: thread.status, effort: thread.effort, access: thread.access,
            cursor: page.cursor, sequence: page.seq, before: page.before)
    }
}
