import Foundation
import LilCodeClient
import LilCodeSDK

/// A separate read-only connection for the sidebar. Its public result has
/// neither a bearer nor an API object and cannot run or approve anything.
struct SidebarReader: Sendable {
    private let api: LilCodeAPI
    private let grant: LilCodeAPI.ClientAccess
    private let deviceID: String
    private let launch: ServiceLaunch

    static func open(_ service: any LocalSetupService) async throws -> Self {
        let session = try await service.session(projectID: nil, accountID: nil, scopes: ["read"])
        let endpoint = session.endpoint
        guard endpoint.instanceID != nil, endpoint.version == 1, let id = session.clientID,
            !id.isEmpty, id != "owner"
        else { throw ServiceFailure.denied }
        let api = try LilCodeAPI(loopback: endpoint.url, token: session.token)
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
        let settings = try setup.readSettings() ?? LocalSettings(deviceID: deviceID)
        guard settings.deviceID == deviceID else { throw ServiceFailure.changed }
        async let tools = api.listAgents()
        async let connections = api.listAccounts()
        async let folders = api.listProjects()
        async let history = api.listThreads()
        let (agents, accounts, projects, threads) = try await (tools, connections, folders, history)
        try Task.checkCancellation()
        var result = WorkspaceCatalog(deviceID: deviceID)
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
        for record in settings.accounts {
            let local = record.value
            let choice = local.selection
            let provider = choice.provider
            guard let remote = accounts.first(where: { $0.accountID == local.id }),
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
        for record in settings.projects {
            let folder = record.value
            guard let project = projects.first(where: { $0.projectID == folder.id }), project.trusted,
                project.path?.utf8.elementsEqual(folder.url.path.utf8) != false,
                (try? record.verify()) != nil
            else { continue }
            trusted.insert(folder.id)
            result.projects.append(.init(id: folder.id, name: folder.url.lastPathComponent, path: folder.url.path))
        }
        result.history = threads.filter { thread in
            guard !thread.archived, thread.ownerID == deviceID, let account = thread.accountID,
                owners[account] == thread.agent
            else { return false }
            return thread.projectID.map(trusted.contains) ?? true
        }
        return result
    }

    /// Coalesce bursts during streaming. The initial ready event and each
    /// reconnect force a fresh list, even when invalidations were missed.
    func changes() -> AsyncThrowingStream<Void, Error> {
        AsyncThrowingStream(bufferingPolicy: .bufferingNewest(1)) { output in
            let listener = Task {
                do {
                    for try await _ in try await api.events() {
                        try Task.checkCancellation()
                        output.yield(())
                    }
                    output.finish()
                } catch { output.finish(throwing: error) }
            }
            output.onTermination = { _ in listener.cancel() }
        }
    }
}

extension WorkspaceCatalog {
    /// A conversation outside the active grant is a title and destination.
    /// Only the selected account feed can provide messages and actions.
    func apply(to state: inout ConnectedState) {
        state.accounts = accounts
        state.projects = projects
        state.pendingProjectNames = pendingProjectNames
        state.harnesses = harnesses
        let titles = Dictionary(uniqueKeysWithValues: accounts.map { ($0.id, $0) })
        let active = Set(state.threads.map(\.id))
        for thread in history where thread.projectID == state.projectID {
            guard let id = thread.accountID, id != state.accountID, let owner = titles[id],
                !active.contains(thread.threadID)
            else { continue }
            var item = ConnectedState.Row(
                id: thread.threadID, title: thread.title, model: thread.model ?? "Default")
            item.owner = owner
            item.pinned = thread.pinned
            item.age = WorkspaceAccess.age(thread.updatedAt)
            item.updatedAt = thread.updatedAt
            item.input.worktree = thread.location.kind == "newWorktree"
            if thread.knownStatus == .running || thread.knownStatus == .stopping { item.status = .working }
            item.needsReview = thread.knownStatus == .waiting
            state.threads.append(item)
        }
        if state.threads.count > active.count {
            state.threads.sort { $0.updatedAt > $1.updatedAt }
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
    func observeSidebar(using service: LocalService, reader current: SidebarReader? = nil) {
        sidebarUpdates?.cancel()
        sidebarUpdates = Task { [weak self, setup, clock] in
            do {
                let reader: SidebarReader
                if let current { reader = current } else { reader = try await SidebarReader.open(service) }
                var delay = Duration.milliseconds(250)
                while !Task.isCancelled {
                    do {
                        for try await _ in reader.changes() {
                            let next = try await reader.read(setup)
                            guard !Task.isCancelled, let self, !quitting, self.service === service else { return }
                            updateCatalog(next)
                            delay = .milliseconds(250)
                            try await clock.sleep(for: .milliseconds(160))
                        }
                    } catch LilCodeAPI.Failure.server(401, _, _), LilCodeAPI.Failure.server(403, _, _) {
                        throw ServiceFailure.denied
                    } catch is CancellationError { return } catch let problem as ServiceFailure {
                        throw problem
                    } catch let problem as LocalSetupError { throw problem } catch {
                        // Reconnect the same reader, never restart a stopped service.
                    }
                    try await clock.sleep(for: delay)
                    delay = min(.seconds(8), delay * 2)
                }
            } catch {
                guard !Task.isCancelled, let self, !quitting, self.service === service else { return }
                var local = catalog
                local.history = []
                local.harnesses = []
                updateCatalog(local)
            }
        }
    }
}
