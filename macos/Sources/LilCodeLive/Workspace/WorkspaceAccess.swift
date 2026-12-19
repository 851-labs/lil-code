import Foundation
import LilCodeSDK

/// A managed subscription is a distinct owner operation. It is never the
/// fallback for a rejected or unavailable scoped request.
struct WorkspaceAccess: Sendable {
    let service: LocalService
    let session: ServiceSession
    let scope: DraftScope
    let api: LilCodeAPI
    let grant: LilCodeAPI.ClientAccess
    let methods: [LilCodeAPI.Method]
    let agent: String
    let project: String
    let account: String
    let subscription: Bool

    var hasApproval: Bool { supports("approval.respond", grant: "approve") }
    var canStart: Bool { supports("thread.start", grant: "run") }
    var canContinue: Bool { supports("turn.start", grant: "run") }
    var canStop: Bool { supports("turn.cancel", grant: "run") }

    private func supports(_ method: String, grant permission: String) -> Bool {
        grant.scopes.contains(permission)
            && methods.contains { $0.name == method && $0.grant == permission && $0.mutation }
    }

    static func connect(_ workspace: LocalWorkspace, service: LocalService) async throws -> Self {
        let selection = workspace.selection
        return try await open(
            service: service, session: workspace.session, projectID: workspace.projectID,
            accountID: workspace.accountID, agent: selection.provider.rawValue,
            project: selection.project.lastPathComponent,
            account: workspace.accountName,
            subscription: selection.keyAccountID == nil)
    }

    static func open(
        service: LocalService, session: ServiceSession, projectID: String, accountID: String?,
        agent: String, project: String, account: String, subscription: Bool
    ) async throws -> Self {
        let endpoint = session.endpoint
        let api = try LilCodeAPI(loopback: endpoint.url, token: session.token)
        let info = try await api.hello()
        guard info.version == 1, endpoint.version == 1, info.capabilities.contains("sse") else {
            throw ServiceFailure.incompatible
        }
        guard info.deviceID == endpoint.deviceID else { throw ServiceFailure.changed }
        let grant = try await api.currentClient()
        let allowed: Set<String> = subscription ? ["read", "run"] : ["read", "run", "approve"]
        guard grant.clientID != "owner", grant.projectID == projectID, grant.accountID == accountID,
            session.clientID == nil || session.clientID == grant.clientID,
            grant.scopes.contains("read"), grant.scopes.isSubset(of: allowed),
            !subscription || (accountID != nil && endpoint.instanceID != nil)
        else { throw ServiceFailure.denied }
        let methods = try await api.listMethods()
        let scope = DraftScope(
            deviceID: info.deviceID, clientID: grant.clientID, projectID: projectID, accountID: accountID)
        return Self(
            service: service, session: session, scope: scope, api: api, grant: grant, methods: methods,
            agent: agent, project: project, account: account, subscription: subscription)
    }

    func recheck() async throws {
        let info = try await api.hello()
        guard info.deviceID == scope.deviceID, info.version == 1, info.capabilities.contains("sse") else {
            throw ServiceFailure.changed
        }
        guard try await api.currentClient() == grant else { throw ServiceFailure.denied }
        try Task.checkCancellation()
    }

    func permits(_ row: LilCodeAPI.ThreadRecord) -> Bool {
        guard row.projectID == scope.projectID, row.ownerID == scope.deviceID,
            row.accountID == scope.accountID, agent == row.agent, !row.archived,
            row.imported == nil, row.knownStatus != nil, ["local", "newWorktree"].contains(row.location.kind),
            ["read", "edit"].contains(row.access)
        else { return false }
        return !subscription || (row.access == "read" && row.location.kind == "local")
    }

    func feed() -> WorkspaceFeed {
        WorkspaceFeed(
            api: api, access: grant, methods: methods, accountID: scope.accountID, projectID: scope.projectID)
    }

    func prepare(_ input: SavedDraft, threadID: String?) throws -> LilCodeAPI.PreparedMutation<LilCodeAPI.Receipt>
    {
        guard let requestID = input.requestID else { throw ServiceFailure.invalidRequest }
        if let threadID {
            guard canContinue else { throw ServiceFailure.denied }
            return try api.prepareTurnStart(requestID: requestID, threadID: threadID, prompt: input.text)
        }
        guard canStart, !subscription || (input.location == .local && input.access == .read) else {
            throw ServiceFailure.denied
        }
        return try api.prepareThreadStart(
            requestID: requestID, projectID: scope.projectID, prompt: input.text,
            location: input.location == .local ? .local : .newWorktree(base: input.baseBranch),
            agent: agent, accountID: scope.accountID, access: input.access == .edit ? .edit : .read)
    }

    func submit(_ request: LilCodeAPI.PreparedMutation<LilCodeAPI.Receipt>) async throws -> LilCodeAPI.Receipt {
        try await recheck()
        if !subscription { return try await request.send() }
        guard let instance = session.endpoint.instanceID, let accountID = scope.accountID else {
            throw ServiceFailure.denied
        }
        return try await request.sendNative { method, body in
            try await service.nativeStart(
                method: method, body: body, instanceID: instance, projectID: scope.projectID,
                accountID: accountID, agent: agent)
        }
    }

    func review(_ row: LilCodeAPI.ThreadRecord, pending: [LilCodeAPI.Approval]) -> ApprovalReview {
        ApprovalReview(
            pending: pending, thread: row, ownerID: scope.deviceID, projectID: scope.projectID,
            accountID: scope.accountID, now: Self.now)
    }

    static var now: UInt64 { UInt64(max(0, Date().timeIntervalSince1970 * 1000)) }

    func decide(
        _ decision: LilCodeAPI.ApprovalDecision, shown: ApprovalReview
    ) async throws {
        guard hasApproval, let request = shown.approval else { throw ServiceFailure.denied }
        try await recheck()
        let page = try await api.readTranscript(id: request.threadID, limit: 1)
        let current = review(page.thread, pending: page.pending)
        guard permits(page.thread), shown.permits(decision, current: current, now: Self.now) else {
            throw ServiceFailure.changed
        }
        try await api.prepareApprovalResponse(
            threadID: request.threadID, turnID: request.turnID, approvalID: request.approvalID,
            decision: decision
        ).send()
    }

    func cancel(_ row: LilCodeAPI.ThreadRecord) async throws {
        guard canStop, permits(row), row.knownStatus == .running || row.knownStatus == .waiting else {
            throw ServiceFailure.denied
        }
        try await recheck()
        try await api.prepareTurnCancel(threadID: row.threadID, turnID: row.turnID).send()
    }
}
