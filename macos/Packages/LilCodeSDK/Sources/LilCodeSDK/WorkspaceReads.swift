import Foundation

extension LilCodeAPI {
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

    public func listAgents() async throws -> [AgentInfo] {
        let response = try await Self.perform {
            try await client.agentList(body: .json(.init())).ok.body.json
        }
        var names = Set<String>()
        return try response.agents.map {
            guard Self.hasReadIDs($0.agent), names.insert($0.agent).inserted else { throw Failure.invalidResponse }
            return AgentInfo(agent: $0.agent, available: $0.available, requiresAccount: $0.requiresAccount)
        }
    }

    public func listAccounts() async throws -> [AccountInfo] {
        let response = try await Self.perform {
            try await client.accountList(body: .json(.init())).ok.body.json
        }
        var ids = Set<String>()
        return try response.accounts.map {
            guard Self.hasReadIDs($0.accountId, $0.agent), ids.insert($0.accountId).inserted else {
                throw Failure.invalidResponse
            }
            return AccountInfo(
                accountID: $0.accountId, name: $0.name, agent: $0.agent, provider: $0.provider,
                auth: $0.auth, credentialStatus: $0.credentialStatus)
        }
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
        var ids = Set<String>()
        return try list.projects.map {
            guard Self.hasReadIDs($0.projectId), ids.insert($0.projectId).inserted else {
                throw Failure.invalidResponse
            }
            return Project(projectID: $0.projectId, name: $0.name, path: $0.path, trusted: $0.trusted)
        }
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
