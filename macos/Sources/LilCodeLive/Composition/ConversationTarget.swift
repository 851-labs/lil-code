import Foundation
import LilCodeClient
import LilCodeSDK

/// Only the read grant can nominate a destination. A name, title or sidebar
/// section never selects credentials, a project binding or a checkout.
struct ConversationTarget: Sendable {
    let reader: String
    let device: String
    let row: LilCodeAPI.ThreadRecord
    let entry: ConversationDirectory.Entry
    let account: ConnectedState.Account?
    let project: ConnectedState.Project?
    let binding: String?
    var id: String { row.threadID }
    var resumable: Bool { !entry.archived && entry.canResume && account?.needsConnection == false }

    init?(_ id: String, in catalog: WorkspaceCatalog) {
        guard let directory = catalog.directory, let row = catalog.history[id],
            row.threadID.utf8.elementsEqual(id.utf8), var entry = directory.entries[id],
            entry.ownerID == row.ownerID, entry.accountID == row.accountID,
            entry.projectID == row.projectID
        else { return nil }
        // A pending change can only reduce access. Keep an archived page
        // readable until the restore and the next authorized read complete.
        entry.archived = entry.archived || row.archived
        self.reader = directory.readerID
        self.device = directory.deviceID
        self.row = row
        self.entry = entry
        let local = row.ownerID == device
        self.account = local ? catalog.accounts.first { $0.id == row.accountID } : nil
        self.project = local ? catalog.projects.first { $0.id == row.projectID } : nil
        self.binding = local ? row.projectID.flatMap { catalog.projectBindings[$0] } : nil
    }

    func matches(_ record: LilCodeAPI.ThreadRecord) -> Bool {
        row.matches(record) && row.location == record.location && row.archived == record.archived
            && row.imported == record.imported
    }

    func valid(in catalog: WorkspaceCatalog) -> Bool {
        guard let next = Self(id, in: catalog) else { return false }
        return next.reader == reader && next.device == device && matches(next.row)
            && next.resumable == resumable && account == next.account && project == next.project
            && binding == next.binding
    }
}

extension LocalSetup {
    /// Opening known history never changes the current account or runs
    /// provider setup. Only the exact, already saved identity may resume.
    func resume(_ target: ConversationTarget, using service: LocalService) async throws -> LocalWorkspace {
        guard target.resumable, let account = target.account, target.row.ownerID == target.device,
            target.project?.id == target.row.projectID
        else { throw LocalSetupError.accountChanged }
        return try await resume(
            account: account, agent: target.row.agent, device: target.device,
            projectID: target.row.projectID, binding: target.binding, using: service)
    }

    func resume(
        account: ConnectedState.Account, agent: String, device: String, projectID: String?,
        binding: String?, using service: LocalService
    ) async throws -> LocalWorkspace {
        guard let settings = try readSettings(), settings.deviceID == device,
            let saved = settings.accounts.first(where: { $0.value.id == account.id })
        else { throw LocalSetupError.accountChanged }
        let choice = saved.value.selection
        guard choice.isValid, choice.provider.rawValue == agent,
            choice.isSubscription == account.subscription, service.launch[choice.provider] == choice.executable,
            FileIdentity.executable(choice.executable) == saved.tool
        else { throw LocalSetupError.accountChanged }
        let project = settings.projects.first { $0.value.id == projectID }
        guard projectID == project?.value.id, binding == project.map({ "\($0.folder.device):\($0.folder.inode)" })
        else { throw LocalSetupError.trustRequired }
        try project?.verify()
        try Task.checkCancellation()
        let session = try await service.session(
            projectID: projectID, accountID: account.id,
            scopes: projectID == nil ? ["read", "run"] : ["read", "run", "approve"])
        guard session.endpoint.deviceID == settings.deviceID else { throw ServiceFailure.changed }
        return LocalWorkspace(
            selection: choice, primaryEditorID: settings.primaryEditorID, project: project,
            accountID: account.id, accountName: account.name, session: session)
    }
}

extension WorkspaceAccess {
    /// Verify the editor before attaching its saved draft. The shared feed
    /// loads the full transcript once, with typing already available.
    func authorizeSelection(_ target: ConversationTarget) async throws -> LilCodeAPI.ThreadRecord {
        guard permits(target.row), scope.projectBinding == target.binding else { throw ServiceFailure.denied }
        try await recheck(checkProject: true)
        let rows = try await api.listThreads(projectID: scope.projectID)
        guard let row = rows.first(where: { target.matches($0) }), permits(row),
            try await api.currentClient() == grant
        else { throw ServiceFailure.changed }
        return row
    }
}
