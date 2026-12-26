import MisoSDK

/// Effective read access is the intersection of the catalog, current grant and
/// the workspace the user opened. Validate provider account and owner separately.
struct FeedSource: Sendable {
    struct Request: Sendable {
        let view: WorkspaceView
        let fresh: Bool
        let previous: [String: FeedTranscript]
        let finished: Set<String>
        let selected: Set<String>
        let older: [String: UInt64]
    }

    let api: MisoAPI
    let projectID: String?
    let issue: WorkspaceView.Phase?
    private let accountID: String
    private let ownerID: String
    private let branches: Bool
    private let reviews: Bool

    init(
        api: MisoAPI, access: MisoAPI.ClientAccess, methods: [MisoAPI.Method],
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
        } else if !supports("workspace.read") || !supports("thread.read") {
            issue = .unsupported
        } else {
            issue = nil
        }
        branches = access.scopes.contains("git") && supports("git.branch.list", grant: "git")
        reviews = projectID != nil && supports("changes.diff")
    }

    /// Apply the exact scope before fetching transcripts or patches.
    private func includes(_ row: MisoAPI.ThreadRecord, in project: MisoAPI.Project?) -> Bool {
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

    func project(_ workspace: MisoAPI.Workspace, onto view: WorkspaceView) -> WorkspaceView {
        var next = view
        next.projects = workspace.projects.filter { sameID($0.projectID, projectID) }
        let project = next.projects.first
        if projectID != nil && project?.trusted != true {
            next.threads = []
            next.branches = [:]
        } else {
            next.threads = workspace.threads.filter { includes($0, in: project) }
        }
        let allowed = Dictionary(uniqueKeysWithValues: next.threads.map { ($0.threadID, $0) })
        next.transcripts = view.transcripts.filter { id, history in
            guard let row = allowed[id] else { return false }
            return history.thread.matches(row) && includes(history.thread, in: project)
        }
        next.changes = view.changes.filter { id, patch in
            guard let row = allowed[id], !row.isActive, ["read", "edit"].contains(row.access),
                next.transcripts[id]?.thread.access == row.access
            else { return false }
            return sameID(row.turnID, patch.turnID)
        }
        return next
    }

    /// Conversations to open: the visible ones, and a few active in the
    /// background, whose rows show the question or approval they wait for.
    /// A busy list keeps to its summaries. Once open, a page follows the stream.
    func missing(from view: WorkspaceView, selected: Set<String>) -> Set<String> {
        let active = view.threads.lazy.filter { $0.isActive && !selected.contains($0.threadID) }
        let prefetch = active.prefix(5).count <= 4
        return Set(
            view.threads.lazy.filter {
                view.transcripts[$0.threadID] == nil
                    && (selected.contains($0.threadID) || (prefetch && $0.isActive))
            }.map(\.threadID))
    }

    func read(_ request: Request) async throws -> WorkspaceView {
        var next = request.view
        let project = next.projects.first
        let missing = missing(from: request.view, selected: request.selected)
        for (index, row) in request.view.threads.enumerated() {
            let id = row.threadID
            let load = missing.contains(id)
            if load || request.older[id] != nil {
                let previous = request.previous[id].flatMap { $0.thread.matches(row) ? $0 : nil }
                let before = load ? nil : request.older[id]
                let page = try await api.readTranscript(id: id, before: before)
                guard includes(page.thread, in: project), page.thread.matches(row),
                    page.sequence >= (previous?.sequence ?? .min)
                else { throw MisoAPI.Failure.invalidResponse }
                if let before, let previous, previous.before == before {
                    next.transcripts[id] = FeedTranscript(prefix: page, history: previous)
                } else {
                    next.transcripts[id] = FeedTranscript(head: page, history: nil)
                    next.threads[index] = page.thread
                }
            }
            guard reviews, load || request.finished.contains(id), let history = next.transcripts[id],
                ["read", "edit"].contains(history.thread.access), !history.thread.isActive,
                let latest = history.turns.last, sameID(latest.turnID, history.thread.turnID),
                latest.access == history.thread.access
            else { continue }
            let turn = history.thread.turnID
            if let patch = try await optionalRead({ try await api.changesDiff(threadID: id, turnID: turn) }),
                sameID(patch.ownerID, row.ownerID)
            {
                next.changes[id] = patch
            }
        }
        if request.fresh, branches, let project, project.trusted, project.path != nil {
            next.branches[project.projectID] = try await optionalRead {
                try await api.listBranches(projectID: project.projectID)
            }
        }
        next.phase = .ready
        next.status = nil
        next.readFailed = false
        return next
    }

    /// A non-Git directory or a turn without a saved patch must not hide
    /// the transcript or approvals. Cancellation and revocation always win.
    private func optionalRead<T>(_ read: () async throws -> T) async throws -> T? {
        do {
            return try await read()
        } catch MisoAPI.Failure.server(let status, _, _) where status == 401 || status == 403 {
            throw MisoAPI.Failure.server(status: status, code: nil, message: nil)
        } catch {
            try Task.checkCancellation()
            return nil
        }
    }

}

/// Opaque identifiers can differ even when Swift compares the strings as
/// canonically equivalent. Missing IDs only match other missing IDs.
func sameID(_ actual: String?, _ expected: String?) -> Bool {
    guard let actual, let expected else { return actual == nil && expected == nil }
    return actual.utf8.elementsEqual(expected.utf8)
}

extension MisoAPI.ThreadRecord {
    func matches(_ other: Self) -> Bool {
        sameID(threadID, other.threadID) && sameID(projectID, other.projectID)
            && sameID(ownerID, other.ownerID) && sameID(accountID, other.accountID) && agent == other.agent
    }

    var isActive: Bool {
        switch knownStatus {
        case .running, .waiting, .stopping: true
        default: false
        }
    }
}
