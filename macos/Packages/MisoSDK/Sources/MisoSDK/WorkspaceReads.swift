import Foundation

extension MisoAPI {
    /// Availability describes a configured executable, never proof of a login.
    public struct AgentInfo: Equatable, Sendable {
        public let agent: String
        public let available: Bool
        public let requiresAccount: Bool
    }

    /// Public account metadata only. No key, token or provider identity.
    public struct AccountInfo: Equatable, Sendable {
        public let accountID: String
        public let name: String
        public let agent: String
        public let provider: String
        public let auth: String
        public let credentialStatus: String
    }

    /// The complete catalog visible to this grant at one position in the change stream.
    public struct Workspace: Equatable, Sendable {
        public let cursor: String
        public let projects: [Project]
        public let accounts: [AccountInfo]
        public let agents: [AgentInfo]
        public let threads: [ThreadRecord]
        public let sidebar: Sidebar?
    }

    /// Restricted readers receive no shared layout.
    public func readWorkspace() async throws -> Workspace {
        let result = try await Self.perform {
            try await client.workspaceRead(body: .json(.init())).ok.body.json
        }
        try Task.checkCancellation()
        guard Self.hasReadIDs(result.cursor) else { throw Failure.invalidResponse }
        return try Workspace(
            cursor: result.cursor, projects: Self.projects(result.projects),
            accounts: Self.accounts(result.accounts),
            agents: Self.agents(result.agents), threads: Self.threads(result.threads),
            sidebar: result.sidebar.map(Self.sidebar))
    }

    public func listAgents() async throws -> [AgentInfo] {
        let response = try await Self.perform {
            try await client.agentList(body: .json(.init())).ok.body.json
        }
        return try Self.agents(response.agents)
    }

    static func agents(_ values: [Components.Schemas.AgentListResultAgent]) throws -> [AgentInfo] {
        var names = Set<String>()
        return try values.map {
            guard Self.hasReadIDs($0.agent), names.insert($0.agent).inserted else { throw Failure.invalidResponse }
            return AgentInfo(agent: $0.agent, available: $0.available, requiresAccount: $0.requiresAccount)
        }
    }

    public func listAccounts() async throws -> [AccountInfo] {
        let response = try await Self.perform {
            try await client.accountList(body: .json(.init())).ok.body.json
        }
        return try Self.accounts(response.accounts)
    }

    static func accounts(_ values: [Components.Schemas.AccountListResultAccount]) throws -> [AccountInfo] {
        var ids = Set<String>()
        return try values.map {
            guard ids.insert($0.accountId).inserted else { throw Failure.invalidResponse }
            return try account($0)
        }
    }

    static func account(_ value: Components.Schemas.AccountListResultAccount) throws -> AccountInfo {
        guard hasReadIDs(value.accountId, value.agent) else { throw Failure.invalidResponse }
        return AccountInfo(
            accountID: value.accountId, name: value.name, agent: value.agent, provider: value.provider,
            auth: value.auth, credentialStatus: value.credentialStatus)
    }

    public struct ClientAccess: Equatable, Sendable {
        public let clientID: String
        public let projectID: String?
        public let accountID: String?
        public let scopes: Set<String>
    }

    public struct Method: Equatable, Sendable {
        public let name: String
        public let grant: String
        public let mutation: Bool
        public let summary: String
    }

    public struct Project: Equatable, Sendable {
        public let projectID: String
        public let name: String
        public let path: String?
        public let trusted: Bool
    }

    public struct BranchList: Equatable, Sendable {
        public let branch: String?
        public let head: String?
        public let branches: [Branch]
    }

    public struct Branch: Equatable, Sendable {
        public let name: String
        public let head: String
    }

    public struct Worktree: Equatable, Sendable {
        public let threadID: String
        public let baseCommit: String
        public let affectedThreadIDs: [String]
        public let state: String
        public let expectedState: String?
    }

    /// A grant describes the current client, while the catalog describes server capabilities.
    /// Neither a method's presence nor an unfamiliar scope implies permission.
    public func currentClient() async throws -> ClientAccess {
        let access = try await Self.perform {
            try await client.clientCurrent(body: .json(.init())).ok.body.json
        }
        guard Self.hasReadIDs(access.clientId, access.projectId, access.accountId) else {
            throw Failure.invalidResponse
        }
        return ClientAccess(
            clientID: access.clientId, projectID: access.projectId, accountID: access.accountId,
            scopes: Set(access.scopes))
    }

    public func listMethods() async throws -> [Method] {
        let catalog = try await Self.perform {
            try await client.apiList(body: .json(.init())).ok.body.json
        }
        // An ambiguous grant or mutation flag must never select the more permissive entry.
        var names = Set<String>()
        return try catalog.methods.map {
            guard Self.hasReadIDs($0.name), names.insert($0.name).inserted else {
                throw Failure.invalidResponse
            }
            return Method(name: $0.name, grant: $0.grant, mutation: $0.mutation, summary: $0.summary)
        }
    }

    public func listProjects() async throws -> [Project] {
        let list = try await Self.perform {
            try await client.projectList(body: .json(.init())).ok.body.json
        }
        return try Self.projects(list.projects)
    }

    static func projects(_ values: [Components.Schemas.ProjectListResultProjectView]) throws -> [Project] {
        var ids = Set<String>()
        return try values.map {
            guard ids.insert($0.projectId).inserted else { throw Failure.invalidResponse }
            return try project($0)
        }
    }

    static func project(_ value: Components.Schemas.ProjectListResultProjectView) throws -> Project {
        guard hasReadIDs(value.projectId) else { throw Failure.invalidResponse }
        return Project(projectID: value.projectId, name: value.name, path: value.path, trusted: value.trusted)
    }

    public func listBranches(projectID: String, threadID: String? = nil) async throws -> BranchList {
        guard Self.hasReadIDs(projectID, threadID) else { throw Failure.invalidRequest }
        let list = try await Self.perform {
            try await client.gitBranchList(body: .json(.init(projectId: projectID, threadId: threadID)))
                .ok.body.json
        }
        return BranchList(
            branch: list.branch, head: list.head,
            branches: list.branches.map { Branch(name: $0.name, head: $0.head) })
    }

    public func listWorktrees(projectID: String, threadID: String? = nil) async throws -> [Worktree] {
        guard Self.hasReadIDs(projectID, threadID) else { throw Failure.invalidRequest }
        let list = try await Self.perform {
            try await client.worktreeList(body: .json(.init(projectId: projectID, threadId: threadID)))
                .ok.body.json
        }
        return list.worktrees.map {
            Worktree(
                threadID: $0.threadId, baseCommit: $0.baseCommit, affectedThreadIDs: $0.affectedThreadIds,
                state: $0.state, expectedState: $0.expectedState)
        }
    }

    static func hasReadIDs(_ ids: String?...) -> Bool {
        ids.allSatisfy { id in
            guard let id else { return true }
            return !id.contains("\0") && !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
    }
}
