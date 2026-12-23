import Foundation
import LilCodeClient
import LilCodeSDK

/// Every window holds an exact account and optional project grant. An
/// authenticated local start is chosen up front, never on a grant failure.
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
    let isSubscription: Bool
    let projectURL: URL?
    let verifiedProject: LocalSettings.Project?
    private(set) var initialModel: String? = nil

    var hasApproval: Bool { scope.projectID != nil && supports("approval.respond", grant: "approve") }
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
            project: workspace.projectURL?.lastPathComponent ?? "No project",
            account: workspace.accountName,
            isSubscription: selection.isSubscription, projectURL: workspace.projectURL,
            verifiedProject: workspace.project, initialModel: selection.model)
    }

    static func open(
        service: LocalService, session: ServiceSession, projectID: String?, accountID: String,
        agent: String, project: String, account: String, isSubscription: Bool, projectURL: URL? = nil,
        verifiedProject: LocalSettings.Project? = nil, initialModel: String? = nil
    ) async throws -> Self {
        guard
            agent == "opencode"
                ? (!isSubscription && LocalSelection.isOpenCodeModel(initialModel)) : initialModel == nil
        else { throw ServiceFailure.denied }
        let endpoint = session.endpoint
        let api = try LilCodeAPI(loopback: endpoint.url, token: session.token)
        let info = try await api.hello()
        guard info.version == 1, endpoint.version == 1, info.capabilities.contains("sse") else {
            throw ServiceFailure.incompatible
        }
        guard info.deviceID == endpoint.deviceID else { throw ServiceFailure.changed }
        let grant = try await api.currentClient()
        guard info.capabilities.contains("conversationAccess") else {
            throw LocalSetupError.conversationAccessUnsupported(endpoint)
        }
        let allowed: Set<String> = projectID == nil ? ["read", "run"] : ["read", "run", "approve"]
        guard grant.clientID != "owner", !accountID.isEmpty,
            grant.projectID == projectID, grant.accountID == accountID,
            session.clientID == nil || session.clientID == grant.clientID,
            grant.scopes.contains("read"), grant.scopes.isSubset(of: allowed)
        else { throw ServiceFailure.denied }
        let methods = try await api.listMethods()
        if isSubscription || LocalProvider(rawValue: agent) != nil {
            guard LocalProvider(rawValue: agent) != nil, endpoint.instanceID != nil,
                grant.scopes == allowed, session.clientID == grant.clientID
            else { throw ServiceFailure.denied }
            var required = [("thread.start", "run"), ("turn.start", "run"), ("turn.cancel", "run")]
            if projectID != nil { required.append(("approval.respond", "approve")) }
            for (name, permission) in required {
                guard methods.contains(where: { $0.name == name && $0.grant == permission && $0.mutation }) else {
                    throw ServiceFailure.incompatible
                }
            }
        }
        let scope = DraftScope(
            deviceID: info.deviceID, clientID: grant.clientID, projectID: projectID, accountID: accountID,
            projectBinding: verifiedProject.map { "\($0.folder.device):\($0.folder.inode)" })
        return Self(
            service: service, session: session, scope: scope, api: api, grant: grant, methods: methods,
            agent: agent, project: project, account: account,
            isSubscription: isSubscription, projectURL: projectURL, verifiedProject: verifiedProject,
            initialModel: initialModel)
    }

    func recheck(checkProject: Bool = false) async throws {
        let info = try await api.hello()
        guard info.deviceID == scope.deviceID, info.version == 1, info.capabilities.contains("sse") else {
            throw ServiceFailure.changed
        }
        guard info.capabilities.contains("conversationAccess") else {
            throw LocalSetupError.conversationAccessUnsupported(session.endpoint)
        }
        guard try await api.currentClient() == grant else { throw ServiceFailure.denied }
        if checkProject, let verifiedProject {
            // A refresh can race a send. The folder under this path and its
            // server trust must still be the ones the user selected.
            let id = verifiedProject.value.id
            guard scope.projectID == id,
                let project = try await api.listProjects().first(where: { $0.projectID == id }),
                project.trusted, project.path?.utf8.elementsEqual(verifiedProject.value.url.path.utf8) != false
            else { throw LocalSetupError.trustRequired }
            try verifiedProject.verify()
        }
        try Task.checkCancellation()
    }

    func permits(_ row: LilCodeAPI.ThreadRecord) -> Bool {
        guard row.projectID == scope.projectID, row.ownerID == scope.deviceID,
            row.accountID == scope.accountID, agent == row.agent, !row.archived,
            row.imported == nil, row.knownStatus != nil, ["local", "newWorktree"].contains(row.location.kind),
            LilCodeAPI.ThreadAccess(rawValue: row.access) != nil
        else { return false }
        if scope.projectID == nil { return row.access == "none" && row.location.kind == "local" }
        return row.access != "edit" || hasApproval
    }

    func feed() -> WorkspaceFeed {
        WorkspaceFeed(
            api: api, access: grant, methods: methods, accountID: scope.accountID, projectID: scope.projectID,
            ownerID: scope.deviceID)
    }

    func prepare(_ input: SavedDraft, threadID: String?) throws -> LilCodeAPI.PreparedMutation<LilCodeAPI.Receipt>
    {
        guard let requestID = input.requestID,
            let permission = LilCodeAPI.ThreadAccess(rawValue: input.access.rawValue)
        else { throw ServiceFailure.invalidRequest }
        guard scope.projectID != nil || (permission == .none && input.location == .local),
            permission != .edit || hasApproval
        else { throw ServiceFailure.denied }
        if let threadID {
            guard canContinue, let head = input.expectedHeadTurnID else { throw ServiceFailure.denied }
            return try api.prepareTurnStart(
                requestID: requestID, threadID: threadID, prompt: input.text, access: permission,
                expectedHeadTurnID: head)
        }
        guard canStart, input.expectedHeadTurnID == nil,
            permission != .none || input.location == .local
        else { throw ServiceFailure.denied }
        guard input.requestModel == initialModel else { throw ServiceFailure.changed }
        return try api.prepareThreadStart(
            requestID: requestID, accountID: scope.accountID, prompt: input.text, projectID: scope.projectID,
            location: input.location == .local ? .local : .newWorktree(base: input.baseBranch),
            model: initialModel, access: permission)
    }

    func submit(_ request: LilCodeAPI.PreparedMutation<LilCodeAPI.Receipt>) async throws -> LilCodeAPI.Receipt {
        try await recheck(checkProject: true)
        if agent == "fake" && !isSubscription { return try await request.send() }
        guard let instance = session.endpoint.instanceID, LocalProvider(rawValue: agent) != nil else {
            throw ServiceFailure.denied
        }
        return try await request.sendNative { method, body in
            try await service.nativeStart(
                method: method, body: body, instanceID: instance, projectID: scope.projectID,
                accountID: scope.accountID, agent: agent, isSubscription: isSubscription)
        }
    }

    func review(_ row: LilCodeAPI.ThreadRecord, turn: LilCodeAPI.Turn?, pending: [LilCodeAPI.Approval])
        -> ApprovalReview
    {
        ApprovalReview(
            pending: pending, thread: row, turn: turn, ownerID: scope.deviceID, projectID: scope.projectID,
            accountID: scope.accountID, now: Self.now, subscription: isSubscription)
    }

    static var now: UInt64 { UInt64(max(0, Date().timeIntervalSince1970 * 1000)) }

    func decide(
        _ decision: LilCodeAPI.ApprovalDecision, shown: ApprovalReview
    ) async throws {
        if isSubscription {
            try await service.nativeApproval(in: self, decision: decision, shown: shown)
        } else {
            try await verifiedDecision(decision, shown: shown).send()
        }
    }

    func verifiedDecision(
        _ decision: LilCodeAPI.ApprovalDecision, shown: ApprovalReview
    ) async throws -> LilCodeAPI.PreparedMutation<Void> {
        guard hasApproval, let request = shown.approval else { throw ServiceFailure.denied }
        try await recheck(checkProject: decision == .allowOnce)
        let page = try await api.readTranscript(id: request.threadID, limit: 1)
        let current = review(page.thread, turn: page.turns.last, pending: page.pending)
        guard permits(page.thread), shown.permits(decision, current: current, now: Self.now) else {
            throw ServiceFailure.changed
        }
        return try api.prepareApprovalResponse(
            threadID: request.threadID, turnID: request.turnID, approvalID: request.approvalID,
            decision: decision
        )
    }

    func cancel(_ row: LilCodeAPI.ThreadRecord) async throws {
        guard canStop, permits(row), row.knownStatus == .running || row.knownStatus == .waiting else {
            throw ServiceFailure.denied
        }
        try await recheck()
        try await api.prepareTurnCancel(threadID: row.threadID, turnID: row.turnID).send()
    }
}
