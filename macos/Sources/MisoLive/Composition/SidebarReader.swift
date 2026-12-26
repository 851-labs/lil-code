import Foundation
import MisoClient
import MisoSDK

/// A separate read-only connection for the sidebar. Its public result has
/// neither a bearer nor an API object and cannot run or approve anything.
struct SidebarReader: Sendable {
    private let api: MisoAPI
    private let grant: MisoAPI.ClientAccess
    private let deviceID: String
    private let launch: ServiceLaunch

    static func open(_ service: any LocalSetupService) async throws -> Self {
        let session = try await service.session(projectID: nil, accountID: nil, scopes: ["read"])
        let endpoint = session.endpoint
        guard endpoint.instanceID != nil, endpoint.version == 1, let id = session.clientID,
            !id.isEmpty, id != "owner"
        else { throw ServiceFailure.denied }
        let api = try MisoAPI(loopback: endpoint.url, token: session.token)
        let hello = try await api.hello()
        guard hello.version == 1, hello.deviceID == endpoint.deviceID,
            hello.capabilities.contains("conversationAccess"), hello.capabilities.contains("sse")
        else { throw ServiceFailure.incompatible }
        let grant = try await api.currentClient()
        guard grant.clientID == id, grant.scopes == ["read"],
            grant.projectID == nil, grant.accountID == nil
        else { throw ServiceFailure.denied }
        return Self(api: api, grant: grant, deviceID: endpoint.deviceID, launch: service.launch)
    }

    func read(_ setup: LocalSetup) async throws -> WorkspaceCatalog {
        guard try await api.currentClient() == grant else { throw ServiceFailure.denied }
        let snapshot = try await api.readWorkspace()
        guard try await api.currentClient() == grant else { throw ServiceFailure.denied }
        return try await catalog(snapshot, setup: setup)
    }

    fileprivate func catalog(_ snapshot: MisoAPI.Workspace, setup: LocalSetup) async throws -> WorkspaceCatalog {
        try Task.checkCancellation()
        let settings = try setup.readSettings() ?? LocalSettings(deviceID: deviceID)
        guard settings.deviceID == deviceID else { throw ServiceFailure.changed }
        guard let sidebar = snapshot.sidebar else { throw ServiceFailure.denied }
        let agents = snapshot.agents
        let accounts = snapshot.accounts
        let projects = snapshot.projects
        let threads = snapshot.threads
        var result = WorkspaceCatalog(deviceID: deviceID, snapshot: snapshot)
        for provider in LocalProvider.allCases {
            guard let item = agents.first(where: { $0.agent == provider.rawValue && $0.requiresAccount })
            else { continue }
            let available = item.available && launch[provider].flatMap(FileIdentity.executable) != nil
            result.harnesses.append(
                .init(
                    id: provider.rawValue, name: provider.title,
                    setup: available ? (provider.supportsSubscription ? .subscription : .key) : .install))
        }
        var owners = [String: String]()
        let accountsByID = Dictionary(uniqueKeysWithValues: accounts.map { ($0.accountID, $0) })
        for record in settings.accounts {
            let local = record.value
            let choice = local.selection
            let provider = choice.provider
            guard let remote = accountsByID[local.id],
                remote.agent == provider.rawValue,
                remote.provider == (provider == .claude ? "anthropic" : "openai"),
                remote.auth == (choice.isSubscription ? "subscription" : "apiKey"), !remote.name.isEmpty,
                let harness = result.harnesses.first(where: { $0.id == remote.agent })
            else { continue }
            var account = ConnectedState.Account(
                id: local.id, name: remote.name, provider: provider.title, subscription: choice.isSubscription)
            account.needsConnection =
                remote.credentialStatus != (choice.isSubscription ? "localLogin" : "apiKey")
                || harness.setup == .install || launch[provider] != choice.executable
                || FileIdentity.executable(choice.executable) != record.tool
            result.accounts.append(account)
            owners[local.id] = remote.agent
        }
        var trusted = Set<String>()
        let projectsByID = Dictionary(uniqueKeysWithValues: projects.map { ($0.projectID, $0) })
        for record in settings.projects {
            let folder = record.value
            guard let project = projectsByID[folder.id], project.trusted,
                project.path?.utf8.elementsEqual(folder.url.path.utf8) != false,
                (try? record.verify()) != nil
            else { continue }
            trusted.insert(folder.id)
            result.projectBindings[folder.id] = "\(record.folder.device):\(record.folder.inode)"
            result.projects.append(.init(id: folder.id, name: folder.url.lastPathComponent, path: folder.url.path))
        }
        let remote = Set(threads.map(\.ownerID)).subtracting([deviceID]).sorted()
        let hosts = Dictionary(uniqueKeysWithValues: remote.enumerated().map { ($1, "Host \($0 + 1)") })
        let grouping: SidebarGrouping =
            switch sidebar.grouping {
            case .none: .none
            case .project: .project
            case .host: .host
            }
        let entries = threads.map { thread -> ConversationDirectory.Entry in
            let local = thread.ownerID == deviceID
            let known = thread.accountID.flatMap { owners[$0] } == thread.agent
            let canResume =
                local && known && (thread.projectID.map(trusted.contains) ?? true)
                && thread.imported == nil && thread.knownStatus != nil
                && ["local", "newWorktree"].contains(thread.location.kind)
            let project = thread.projectID.map { projectsByID[$0]?.name ?? "Unavailable Project" } ?? "No Project"
            return .init(
                id: thread.threadID, ownerID: thread.ownerID, host: hosts[thread.ownerID] ?? "This Mac",
                projectID: thread.projectID, project: project, accountID: thread.accountID,
                provider: LocalProvider(rawValue: thread.agent)?.title ?? thread.agent,
                canResume: canResume && !thread.archived, title: thread.title, archived: thread.archived,
                updatedAt: thread.updatedAt,
                working: thread.knownStatus == .running || thread.knownStatus == .stopping,
                waiting: thread.knownStatus == .waiting, worktree: thread.location.kind == "newWorktree")
        }
        result.history = Dictionary(uniqueKeysWithValues: threads.map { ($0.threadID, $0) })
        result.directory = ConversationDirectory(
            deviceID: deviceID, readerID: grant.clientID, grouping: grouping, pinned: sidebar.pinned,
            sections: sidebar.sections.map { .init(id: $0.id, name: $0.name, members: $0.threadIDs) },
            entries: entries)
        return result
    }

    func matches(_ directory: ConversationDirectory) -> Bool {
        directory.deviceID == deviceID && directory.readerID == grant.clientID
    }

    func transcript(for row: MisoAPI.ThreadRecord, before: UInt64? = nil) async throws -> MisoAPI.Transcript {
        guard try await api.currentClient() == grant else { throw ServiceFailure.denied }
        let page = try await api.readTranscript(id: row.threadID, before: before)
        guard page.thread.matches(row),
            page.thread.location == row.location, try await api.currentClient() == grant
        else { throw ServiceFailure.changed }
        return page
    }

    /// Only explicit edits request this additional client. Keep the reader,
    /// execution grants and approval grants unchanged on failure.
    func organizer(using service: any LocalSetupService) async throws -> MisoAPI {
        guard try await api.currentClient() == grant else { throw ServiceFailure.denied }
        let session = try await service.session(projectID: nil, accountID: nil, scopes: ["read", "organize"])
        let endpoint = session.endpoint
        guard endpoint.deviceID == deviceID, endpoint.instanceID != nil, endpoint.version == 1,
            let id = session.clientID, !id.isEmpty, id != "owner", id != grant.clientID
        else { throw ServiceFailure.denied }
        let client = try MisoAPI(loopback: endpoint.url, token: session.token)
        let access = try await client.currentClient()
        guard access.clientID == id, access.scopes == ["read", "organize"],
            access.projectID == nil, access.accountID == nil,
            try await client.hello().deviceID == deviceID
        else { throw ServiceFailure.denied }
        let required: Set<String> = [
            "thread.update", "sidebar.group", "section.create", "section.rename", "section.move", "section.delete",
        ]
        let methods = try await client.listMethods()
        guard required.isSubset(of: methods.filter { $0.grant == "organize" && $0.mutation }.map(\.name))
        else { throw ServiceFailure.incompatible }
        return client
    }

    fileprivate func changes(after cursor: String) async throws -> MisoAPI.Changes {
        try await api.events(after: cursor)
    }
}

extension WorkspaceCatalog {
    /// A conversation outside the active grant is a title and destination.
    /// Only the selected account feed can provide messages and actions.
    func apply(to state: inout ConnectedState) {
        state.directory = directory
        state.accounts = accounts
        state.projects = projects
        state.harnesses = harnesses
        let titles = Dictionary(uniqueKeysWithValues: accounts.map { ($0.id, $0) })
        guard let directory else { return }
        // A pending archive takes effect immediately. A restore must also be
        // confirmed in the server's thread record before editing can resume.
        if !state.browsing, let id = state.selected,
            directory.entries[id]?.archived == true || history[id]?.archived == true
        {
            state.showArchivedConversation()
        }
        let active = Set(state.threads.map(\.id))
        for key in directory.order where !active.contains(key) {
            guard let thread = history[key], let entry = directory.entries[key] else { continue }
            var item = ConnectedState.Row(
                id: thread.threadID, title: thread.title, model: thread.model ?? "Default")
            item.owner =
                thread.accountID.flatMap { titles[$0] }
                ?? ConnectedState.Account(
                    id: thread.accountID ?? "", name: entry.host, provider: entry.provider, subscription: false)
            item.pinned = thread.pinned
            item.age = WorkspaceAccess.age(thread.updatedAt)
            item.updatedAt = thread.updatedAt
            item.input.worktree = thread.location.kind == "newWorktree"
            if thread.knownStatus == .running || thread.knownStatus == .stopping { item.status = .working }
            item.needsReview = thread.knownStatus == .waiting
            state.threads.append(item)
        }
        if state.threads.count > active.count {
            state.threads.sort { $0.updatedAt == $1.updatedAt ? $0.id < $1.id : $0.updatedAt > $1.updatedAt }
        }
    }
}

extension WorkspaceAccess {
    /// A title from the shared list is only a hint. Validate it through the
    /// new account grant before selecting the conversation or its draft.
    func verifyConversation(_ id: String) async throws {
        try await recheck(checkProject: true)
        guard let row = try await api.listThreads(projectID: scope.projectID).first(where: { $0.threadID == id }),
            row.ownerID == scope.deviceID, row.projectID == scope.projectID,
            row.accountID == scope.accountID, row.agent == agent, !row.archived
        else { throw ServiceFailure.changed }
    }
}

extension LiveApplication {
    private var browsers: [ConversationBrowser] {
        windows.values.map(\.browser) + draftWindows.values.map(\.browser)
    }

    func observeSidebar(using service: LocalService, reader current: SidebarReader? = nil) {
        guard self.service === service, !quitting else { return }
        // Restored rows can be clicked before the event task gets its first
        // turn. Bind the reader that authorized those rows immediately.
        if let current {
            guard let directory = catalog.directory, current.matches(directory) else { return }
            sidebarReader = current
        }
        sidebarUpdates?.cancel()
        sidebarUpdates = Task { [weak self, setup, clock] in
            do {
                let reader: SidebarReader
                if let current {
                    reader = current
                } else {
                    reader = try await SidebarReader.open(service)
                    guard !Task.isCancelled, self?.service === service else { return }
                    self?.sidebarReader = reader
                }
                var snapshot = current == nil ? nil : self?.catalog.snapshot
                var delay = Duration.milliseconds(250)
                while !Task.isCancelled {
                    var connected = false
                    do {
                        if snapshot == nil {
                            let readAt = ContinuousClock.now
                            let next = try await reader.read(setup)
                            guard !Task.isCancelled, let self, !quitting, self.service === service else { return }
                            snapshot = next.snapshot
                            updateCatalog(next, readAt: readAt)
                            for browser in browsers { browser.reload(using: reader) }
                        }
                        guard let start = snapshot else { throw ServiceFailure.changed }
                        let stream = try await reader.changes(after: start.cursor)
                        connected = true
                        for try await group in stream {
                            guard !Task.isCancelled, let self, !quitting, self.service === service else { return }
                            guard let updated = try snapshot?.applying(group), case .saved(_, let changes) = group
                            else {
                                snapshot = nil
                                break
                            }
                            if changes.contains(where: \.affectsCatalog) {
                                let readAt = ContinuousClock.now
                                let next = try await reader.catalog(updated, setup: setup)
                                guard !Task.isCancelled, !quitting, self.service === service else { return }
                                updateCatalog(next, readAt: readAt)
                            }
                            for browser in browsers {
                                await browser.apply(changes, using: reader)
                            }
                            snapshot = updated
                            delay = .milliseconds(250)
                        }
                        if snapshot == nil { continue }
                    } catch MisoAPI.Failure.server(401, _, _), MisoAPI.Failure.server(403, _, _) {
                        throw ServiceFailure.denied
                    } catch is CancellationError { return } catch let problem as ServiceFailure {
                        throw problem
                    } catch let problem as LocalSetupError { throw problem } catch {
                        // Only an established stream can resume after transport loss.
                        if !connected || error as? MisoAPI.Failure == .invalidResponse { snapshot = nil }
                    }
                    try await clock.sleep(for: delay)
                    delay = min(.seconds(8), delay * 2)
                }
            } catch {
                guard !Task.isCancelled, let self, !quitting, self.service === service else { return }
                sidebarReader = nil
                updateCatalog(WorkspaceCatalog(deviceID: catalog.deviceID))
            }
        }
    }
}
