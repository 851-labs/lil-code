extension MisoAPI.Workspace {
    /// Apply a complete group. A reset invalidates the whole snapshot.
    public func applying(_ group: MisoAPI.ChangeGroup) throws -> Self? {
        guard case .saved(let cursor, let changes) = group else { return nil }
        var projects = projects
        var accounts = accounts
        var threads = threads
        var sidebar = sidebar
        var reorder = false

        // Positions refer to the final list. Remove all movers before inserting any.
        var moving = Set<String>()
        for change in changes {
            switch change {
            case .project(let project, _): moving.insert(project.projectID)
            case .removed("project", let id): moving.insert(id)
            default: break
            }
        }
        if !moving.isEmpty { projects.removeAll { moving.contains($0.projectID) } }
        for change in changes {
            switch change {
            case .project(let project, let position):
                guard position <= projects.count, moving.remove(project.projectID) != nil
                else { throw MisoAPI.Failure.invalidResponse }
                projects.insert(project, at: Int(position))
            case .account(let account):
                if let index = accounts.firstIndex(where: { $0.accountID == account.accountID }) {
                    accounts[index] = account
                } else {
                    accounts.append(account)
                }
            case .thread(let row):
                reorder = true
                if let index = threads.firstIndex(where: { $0.threadID == row.threadID }) {
                    threads[index] = row
                } else {
                    threads.insert(row, at: 0)
                }
            case .sidebar(let next): sidebar = next
            case .removed("project", let id): threads.removeAll { $0.projectID == id }
            case .removed("account", let id):
                accounts.removeAll { $0.accountID == id }
                threads.removeAll { $0.accountID == id }
            case .removed("thread", let id): threads.removeAll { $0.threadID == id }
            default: break
            }
        }
        if reorder {
            // Match the ordering of thread summaries in the snapshot.
            threads.sort { left, right in
                if left.pinned != right.pinned { return left.pinned }
                if left.updatedAt != right.updatedAt { return left.updatedAt > right.updatedAt }
                return left.threadID.utf8.lexicographicallyPrecedes(right.threadID.utf8)
            }
        }
        return Self(
            cursor: cursor, projects: projects, accounts: accounts, agents: agents, threads: threads,
            sidebar: sidebar)
    }
}
