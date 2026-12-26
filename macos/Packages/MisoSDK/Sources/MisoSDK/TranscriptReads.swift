import Foundation

extension MisoAPI {
    public func listThreads(
        projectID: String? = nil, includeArchived: Bool = false
    ) async throws -> [ThreadRecord] {
        guard Self.hasReadIDs(projectID) else { throw Failure.invalidRequest }
        let list = try await Self.perform {
            try await client.threadList(
                body: .json(.init(includeArchived: includeArchived ? true : nil, projectId: projectID))
            ).ok.body.json
        }
        var ids = Set<String>()
        return try list.threads.map { thread in
            guard projectID == nil || projectID == thread.projectId,
                Self.hasReadIDs(
                    thread.threadId, thread.projectId, thread.ownerId, thread.turnId, thread.accountId),
                ids.insert(thread.threadId).inserted
            else { throw Failure.invalidResponse }
            return ThreadRecord(thread)
        }
    }

    /// Read the newest complete turns or continue with the previous page's exclusive `before`.
    /// The server can return fewer turns than requested to keep the page within its byte limit.
    public func readTranscript(
        id: String, before: UInt64? = nil, limit: UInt? = nil
    ) async throws -> Transcript {
        guard Self.hasReadIDs(id), limit.map({ (1...100).contains($0) }) ?? true else {
            throw Failure.invalidRequest
        }
        let page = try await Self.perform {
            try await client.threadRead(body: .json(.init(before: before, limit: limit, threadId: id)))
                .ok.body.json
        }
        try Task.checkCancellation()
        let head = page.thread
        guard head.threadId == id, Self.hasReadIDs(head.projectId, head.ownerId, head.turnId, head.accountId)
        else { throw Failure.invalidResponse }
        if let before, let next = page.before, next >= before { throw Failure.invalidResponse }

        var turnIDs = Set<String>()
        let turns = try page.turns.map { turn in
            guard turn.threadId == id, turn.ownerId == head.ownerId,
                Self.hasReadIDs(turn.turnId), turnIDs.insert(turn.turnId).inserted
            else { throw Failure.invalidResponse }
            return Turn(
                threadID: id, ownerID: turn.ownerId, turnID: turn.turnId,
                number: turn.number, startedAt: turn.startedAt, finishedAt: turn.finishedAt,
                access: turn.access, status: turn.status, error: turn.error)
        }
        var entryIDs = Set<String>()
        let entries = try page.entries.map { value in
            let entry = value.header
            guard entry.threadId == id, entry.ownerId == head.ownerId, turnIDs.contains(entry.turnId),
                Self.hasReadIDs(entry.entryId), entryIDs.insert(entry.entryId).inserted
            else { throw Failure.invalidResponse }
            return Entry(
                threadID: id, ownerID: entry.ownerId, turnID: entry.turnId, entryID: entry.entryId,
                position: entry.position, kind: try value.kind(projectID: head.projectId))
        }
        let question = try page.question.map { question in
            guard question.threadId == id, question.turnId == head.turnId, Self.hasReadIDs(question.questionId)
            else { throw Failure.invalidResponse }
            return Question(
                threadID: id, turnID: question.turnId, questionID: question.questionId,
                fields: question.fields.map(Question.Field.init), expiresAt: question.expiresAt)
        }
        var approvalIDs = Set<String>()
        let pending = try page.pending.map { approval in
            guard approval.threadId == id, approval.turnId == head.turnId, approval.agent == head.agent,
                Self.hasReadIDs(approval.approvalId), approvalIDs.insert(approval.approvalId).inserted
            else { throw Failure.invalidResponse }
            return try Approval(approval)
        }
        return Transcript(
            sequence: page.seq, thread: ThreadRecord(head), turns: turns,
            entries: entries, question: question, pending: pending, before: page.before)
    }
}

extension MisoAPI.Approval {
    fileprivate init(_ value: Components.Schemas.ThreadReadResultApproval) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        // The action is open JSON. Keep nested parameters and unknown keys, even on known kinds.
        guard let action = try? encoder.encode(value.action) else { throw MisoAPI.Failure.invalidResponse }
        let fields = value.action.value as? [String: Any?]
        self.init(
            threadID: value.threadId, turnID: value.turnId, approvalID: value.approvalId,
            agent: value.agent, cwd: value.cwd, actionJSON: String(decoding: action, as: UTF8.self),
            kind: fields?["kind"] as? String, scope: value.scope,
            choices: value.choices, expiresAt: value.expiresAt)
    }
}

// OpenAPI generates distinct types for the two response shapes. Convert them directly so a
// sidebar refresh never has to serialize and decode the returned threads a second time.
extension MisoAPI.ThreadRecord {
    fileprivate init(_ thread: Components.Schemas.ThreadListResultThread) {
        let location: Location =
            switch thread.location {
            case .case1(let local): Location(kind: local.kind.rawValue, base: nil)
            case .case2(let tree): Location(kind: tree.kind.rawValue, base: tree.base)
            }
        self.init(
            threadID: thread.threadId, projectID: thread.projectId, ownerID: thread.ownerId,
            title: thread.title, agent: thread.agent, accountID: thread.accountId,
            model: thread.model, effort: thread.effort, location: location,
            baseCommit: thread.baseCommit, access: thread.access, turnID: thread.turnId,
            status: thread.status, updatedAt: thread.updatedAt,
            pinned: thread.pinned ?? false, archived: thread.archived ?? false,
            parent: thread.parent.map { Parent(parentThreadID: $0.parentThreadId, parentTurnID: $0.parentTurnId) },
            origin: thread.origin.map {
                Origin(
                    operation: $0.operation, sourceThreadID: $0.sourceThreadId, sourceTurnID: $0.sourceTurnId,
                    inheritedTurns: $0.inheritedTurns, providerContext: $0.providerContext,
                    filesRestored: $0.filesRestored)
            },
            imported: thread.imported.map {
                Import(
                    source: $0.source, fingerprint: $0.fingerprint,
                    previewDigest: $0.previewDigest, historyOnly: $0.historyOnly)
            }, path: thread.path)
    }

    fileprivate init(_ thread: Components.Schemas.ThreadReadResultThread) {
        let location: Location =
            switch thread.location {
            case .case1(let local): Location(kind: local.kind.rawValue, base: nil)
            case .case2(let tree): Location(kind: tree.kind.rawValue, base: tree.base)
            }
        self.init(
            threadID: thread.threadId, projectID: thread.projectId, ownerID: thread.ownerId,
            title: thread.title, agent: thread.agent, accountID: thread.accountId,
            model: thread.model, effort: thread.effort, location: location,
            baseCommit: thread.baseCommit, access: thread.access, turnID: thread.turnId,
            status: thread.status, updatedAt: thread.updatedAt,
            pinned: thread.pinned ?? false, archived: thread.archived ?? false,
            parent: thread.parent.map { Parent(parentThreadID: $0.parentThreadId, parentTurnID: $0.parentTurnId) },
            origin: thread.origin.map {
                Origin(
                    operation: $0.operation, sourceThreadID: $0.sourceThreadId, sourceTurnID: $0.sourceTurnId,
                    inheritedTurns: $0.inheritedTurns, providerContext: $0.providerContext,
                    filesRestored: $0.filesRestored)
            },
            imported: thread.imported.map {
                Import(
                    source: $0.source, fingerprint: $0.fingerprint,
                    previewDigest: $0.previewDigest, historyOnly: $0.historyOnly)
            }, path: thread.path)
    }
}
