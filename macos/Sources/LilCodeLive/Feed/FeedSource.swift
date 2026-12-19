import LilCodeSDK

/// Effective read access is the intersection of the catalog, current grant and
/// the workspace the user opened. Validate provider account and owner separately.
struct FeedSource: Sendable {
    struct Request: Sendable {
        let view: WorkspaceView
        let selected: Set<String>
        let older: [String: UInt64]
    }

    let api: LilCodeAPI
    let projectID: String?
    let issue: WorkspaceView.Phase?
    private let accountID: String?
    private let branches: Bool
    private let reviews: Bool

    init(
        api: LilCodeAPI, access: LilCodeAPI.ClientAccess, methods: [LilCodeAPI.Method],
        accountID: String?, projectID: String?
    ) {
        self.api = api
        self.accountID = accountID ?? access.accountID
        self.projectID = projectID ?? access.projectID
        func allows(_ grant: String) -> Bool {
            access.scopes.contains("admin") || access.scopes.contains(grant)
        }
        func supports(_ name: String, grant: String = "read") -> Bool {
            methods.contains { $0.name == name && $0.grant == grant && !$0.mutation }
        }

        if !allows("read") || (access.accountID != nil && self.accountID != access.accountID)
            || (access.projectID != nil && self.projectID != access.projectID)
        {
            issue = .denied
        } else if !supports("project.list") || !supports("thread.list") || !supports("thread.read") {
            issue = .unsupported
        } else {
            issue = nil
        }
        branches = allows("git") && supports("git.branch.list", grant: "git")
        reviews = supports("changes.diff")
    }

    func read(_ request: Request) async throws -> WorkspaceView {
        var next = WorkspaceView()
        next.phase = .ready
        next.generation = request.view.generation
        next.projects = try await api.listProjects().filter { projectID == nil || $0.projectID == projectID }
        let projects = Set(next.projects.map(\.projectID))
        let threads = try await api.listThreads(projectID: projectID, includeArchived: true)
        for row in threads
        where projects.contains(row.projectID) && (accountID == nil || row.accountID == accountID) {
            try Task.checkCancellation()
            let id = row.threadID
            let previous = request.view.transcripts[id].flatMap { $0.thread.matches(row) ? $0 : nil }
            let needed =
                request.selected.contains(id) || request.older[id] != nil
                || row.isActive || previous?.thread.isActive == true
            guard needed else {
                next.threads.append(row)
                if previous?.thread == row {
                    next.transcripts[id] = previous
                    next.changes[id] = request.view.changes[id]
                }
                continue
            }

            let history = try await history(for: row, previous: previous, older: request.older[id])
            next.threads.append(history.thread)
            next.transcripts[id] = history
            if reviews && !history.thread.isActive {
                let turn = history.thread.turnID
                if let patch = try await optionalRead({ try await api.changesDiff(threadID: id, turnID: turn) }),
                    patch.ownerID == row.ownerID
                {
                    next.changes[id] = patch
                }
            }
        }
        if branches {
            for project in next.projects where project.trusted && project.path != nil {
                next.branches[project.projectID] = try await optionalRead {
                    try await api.listBranches(projectID: project.projectID)
                }
            }
        }
        return next
    }

    /// A non-Git directory or a turn without a saved patch must not hide
    /// the transcript or approvals. Cancellation and revocation always win.
    private func optionalRead<T>(_ read: () async throws -> T) async throws -> T? {
        do {
            return try await read()
        } catch LilCodeAPI.Failure.server(let status, _, _) where status == 401 || status == 403 {
            throw LilCodeAPI.Failure.server(status: status, code: nil, message: nil)
        } catch {
            try Task.checkCancellation()
            return nil
        }
    }

    private func history(
        for row: LilCodeAPI.ThreadRecord, previous: FeedTranscript?, older: UInt64?
    ) async throws -> FeedTranscript {
        var result = previous
        func page(before: UInt64?) async throws -> LilCodeAPI.Transcript {
            let page = try await api.readTranscript(id: row.threadID, before: before)
            guard page.thread.matches(row), page.sequence >= (result?.sequence ?? .min)
            else { throw LilCodeAPI.Failure.invalidResponse }
            return page
        }
        // Older pages report the current head too. Always read that head last
        // so new turns or approvals cannot be paired with an out-of-date tail.
        if let older, let previous, older == previous.before {
            let prefix = try await page(before: older)
            result = FeedTranscript(prefix: prefix, history: previous)
        }
        return FeedTranscript(head: try await page(before: nil), history: result)
    }
}

extension LilCodeAPI.ThreadRecord {
    fileprivate func matches(_ other: Self) -> Bool {
        threadID == other.threadID && projectID == other.projectID
            && ownerID == other.ownerID && accountID == other.accountID
    }

    fileprivate var isActive: Bool {
        switch knownStatus {
        case .running, .waiting, .stopping: true
        default: false
        }
    }
}
