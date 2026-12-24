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
    private let accountID: String
    private let ownerID: String
    private let branches: Bool
    private let reviews: Bool

    init(
        api: LilCodeAPI, access: LilCodeAPI.ClientAccess, methods: [LilCodeAPI.Method],
        accountID: String, projectID: String?, ownerID: String
    ) {
        self.api = api
        self.accountID = accountID
        self.projectID = projectID
        self.ownerID = ownerID
        func supports(_ name: String, grant: String = "read") -> Bool {
            methods.contains { $0.name == name && $0.grant == grant && !$0.mutation }
        }

        if !access.scopes.contains("read") || !sameID(access.accountID, accountID)
            || !sameID(access.projectID, projectID)
        {
            issue = .denied
        } else if (projectID != nil && !supports("project.list"))
            || !supports("thread.list") || !supports("thread.read")
        {
            issue = .unsupported
        } else {
            issue = nil
        }
        branches = access.scopes.contains("git") && supports("git.branch.list", grant: "git")
        reviews = projectID != nil && supports("changes.diff")
    }

    /// An omitted thread.list filter can return every project. Apply the
    /// exact scope before fetching transcripts, active turns or patches.
    private func includes(_ row: LilCodeAPI.ThreadRecord, in project: LilCodeAPI.Project?) -> Bool {
        guard sameID(row.ownerID, ownerID), sameID(row.accountID, accountID), sameID(row.projectID, projectID)
        else { return false }
        if row.access == "none" {
            return row.path == nil && (project != nil || row.location.kind == "local")
        }
        guard let project else { return false }
        // The server hides inactive checkouts. A local turn can only
        // expose its bound folder. A worktree has its own checkout.
        if row.location.kind == "local", let path = row.path { return sameID(path, project.path) }
        return true
    }

    func read(_ request: Request) async throws -> WorkspaceView {
        var next = WorkspaceView()
        next.phase = .ready
        next.generation = request.view.generation
        if let projectID {
            next.projects = try await api.listProjects().filter { sameID($0.projectID, projectID) }
            guard next.projects.first?.trusted == true else { return next }
        }
        let project = next.projects.first
        let threads = try await api.listThreads(projectID: projectID, includeArchived: true)
        // Prefetch a small set of active conversations for quick approval
        // switches. In a busy list the summary already carries live status.
        // Never make every stream compete with the visible transcript.
        let authorized = threads.filter { includes($0, in: project) }
        let backgroundLimit = 4
        let background = authorized.lazy.filter {
            !request.selected.contains($0.threadID)
                && ($0.isActive || request.view.transcripts[$0.threadID]?.thread.isActive == true)
        }
        let prefetch = background.prefix(backgroundLimit + 1).count <= backgroundLimit
        for row in authorized {
            try Task.checkCancellation()
            let id = row.threadID
            let previous = request.view.transcripts[id].flatMap { $0.thread.matches(row) ? $0 : nil }
            let needed =
                request.selected.contains(id) || request.older[id] != nil
                || (prefetch && (row.isActive || previous?.thread.isActive == true))
            guard needed else {
                next.threads.append(row)
                if previous?.thread == row {
                    next.transcripts[id] = previous
                    next.changes[id] = request.view.changes[id]
                }
                continue
            }

            let history = try await history(for: row, in: project, previous: previous, older: request.older[id])
            next.threads.append(history.thread)
            next.transcripts[id] = history
            if reviews, ["read", "edit"].contains(history.thread.access), !history.thread.isActive,
                let latest = history.turns.last, sameID(latest.turnID, history.thread.turnID),
                latest.access == history.thread.access
            {
                let turn = history.thread.turnID
                if let patch = try await optionalRead({ try await api.changesDiff(threadID: id, turnID: turn) }),
                    sameID(patch.ownerID, row.ownerID)
                {
                    next.changes[id] = patch
                }
            }
        }
        if branches, let project, project.path != nil {
            next.branches[project.projectID] = try await optionalRead {
                try await api.listBranches(projectID: project.projectID)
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
        for row: LilCodeAPI.ThreadRecord, in project: LilCodeAPI.Project?, previous: FeedTranscript?,
        older: UInt64?
    ) async throws -> FeedTranscript {
        var result = previous
        func page(before: UInt64?) async throws -> LilCodeAPI.Transcript {
            let page = try await api.readTranscript(id: row.threadID, before: before)
            guard includes(page.thread, in: project), page.thread.matches(row),
                page.sequence >= (result?.sequence ?? .min)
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

/// Opaque identifiers can differ even when Swift compares the strings as
/// canonically equivalent. Missing IDs only match other missing IDs.
private func sameID(_ actual: String?, _ expected: String?) -> Bool {
    guard let actual, let expected else { return actual == nil && expected == nil }
    return actual.utf8.elementsEqual(expected.utf8)
}

extension LilCodeAPI.ThreadRecord {
    func matches(_ other: Self) -> Bool {
        sameID(threadID, other.threadID) && sameID(projectID, other.projectID)
            && sameID(ownerID, other.ownerID) && sameID(accountID, other.accountID) && agent == other.agent
    }

    fileprivate var isActive: Bool {
        switch knownStatus {
        case .running, .waiting, .stopping: true
        default: false
        }
    }
}
