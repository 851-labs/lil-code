import Foundation
import LilCodeClient

package struct LocalSetup: Sendable {
    let settingsURL: URL

    package init(settingsURL: URL = LocalSetup.defaultSettingsURL) {
        self.settingsURL = settingsURL
    }

    package static var defaultSettingsURL: URL {
        LocalInstallation.current.settings
    }

    /// Discovery never starts an executable or queries login state.
    package func detect() -> [LocalProvider: URL] {
        ProviderSearch().detect()
    }

    package func saved() throws -> LocalSelection? {
        try readSettings()?.accounts.first?.value.selection
    }

    package func savedAccounts() throws -> [LocalAccount] {
        try readSettings()?.accounts.map(\.value) ?? []
    }

    package func savedProjects() throws -> [LocalProject] {
        try readSettings()?.projects.map(\.value) ?? []
    }

    private func owner(using service: any LocalSetupService, deviceID: String?) async throws
        -> (ServiceEndpoint, SetupOwner)
    {
        try Task.checkCancellation()
        let endpoint = try await service.ensure()
        guard let instanceID = endpoint.instanceID else { throw ServiceFailure.denied }
        guard deviceID == nil || deviceID == endpoint.deviceID else { throw ServiceFailure.changed }
        let owner = SetupOwner(service: service, instanceID: instanceID)
        try await owner.requireConversationAccess(on: endpoint)
        return (endpoint, owner)
    }

    /// Called only after an explicit request to list separately billed accounts.
    package func keyAccounts(for provider: LocalProvider, using service: any LocalSetupService) async throws
        -> [LocalKeyAccount]
    {
        guard provider.supportsKey, let tool = service.launch[provider], FileIdentity.executable(tool) != nil,
            service.launch.providerNetwork
        else { throw LocalSetupError.missingTool(provider) }
        let (_, owner) = try await owner(using: service, deviceID: readSettings()?.deviceID)
        return try await owner.keyAccounts(for: provider)
    }

    /// Recheck the folder selected in the picker before contacting the service
    /// and again before registering it. Registration grants no file access.
    func register(
        _ url: URL, using service: any LocalSetupService,
        selected: (path: String, identity: FileIdentity)? = nil
    ) async throws -> LocalProject {
        let folder = try FileIdentity.project(url)
        if let selected {
            guard folder.identity == selected.identity, folder.path.utf8.elementsEqual(selected.path.utf8)
            else { throw LocalSetupError.trustRequired }
        }
        let (endpoint, owner) = try await owner(using: service, deviceID: readSettings()?.deviceID)
        let existing = try await owner.project(at: folder.path, restoring: nil)
        try Task.checkCancellation()
        let current = try FileIdentity.project(url)
        guard current.identity == folder.identity, current.path.utf8.elementsEqual(folder.path.utf8) else {
            throw LocalSetupError.trustRequired
        }
        let id = try await owner.trust(path: folder.path, projectID: existing)
        _ = try await owner.project(at: folder.path, restoring: id)
        let project = LocalProject(id: id, url: URL(filePath: folder.path, directoryHint: .isDirectory))
        let record = LocalSettings.Project(value: project, folder: folder.identity)
        try updateSettings(deviceID: endpoint.deviceID) { settings in
            try record.verify()
            settings.projects.removeAll { $0.value.id == project.id || $0.value.url == project.url }
            settings.projects.append(record)
        }
        return project
    }

    /// Restoring an account (including a switch to a saved one) must never
    /// rebind a revoked login. Only a fresh user connection may create one.
    package func connect(
        _ selection: LocalSelection, using service: any LocalSetupService, restoring: Bool = false,
        projectID: String? = nil, primaryEditorID: UUID? = nil, makeCurrent: Bool = true
    ) async throws -> LocalWorkspace {
        try Task.checkCancellation()
        guard selection.launch == service.launch else { throw ServiceFailure.configurationMismatch }
        guard selection.isValid else { throw LocalSetupError.keyAccountUnavailable }
        guard let tool = FileIdentity.executable(selection.executable) else {
            throw LocalSetupError.missingTool(selection.provider)
        }

        let saved = try readSettings()
        let previous = saved?.accounts.first {
            $0.value.selection.provider == selection.provider
                && $0.value.selection.keyAccountID == selection.keyAccountID
        }
        if restoring {
            guard let previous, previous.value.selection == selection else { throw LocalSetupError.accountChanged }
            guard previous.tool == tool else { throw LocalSetupError.missingTool(selection.provider) }
        }
        let project = saved?.projects.first { $0.value.id == projectID }
        guard projectID == nil || project != nil else { throw LocalSetupError.trustRequired }
        try project?.verify()

        let (endpoint, owner) = try await owner(using: service, deviceID: saved?.deviceID)
        if let project {
            _ = try await owner.project(at: project.value.url.path, restoring: project.value.id)
        }
        let account = try await owner.account(for: selection, savedID: previous?.value.id, restoring: restoring)
        try await owner.inspect(selection.provider, accountID: account.id, usingKey: !selection.isSubscription)

        // The client needs run to cancel a turn, and approve only for a
        // trusted project. Every turn separately specifies file access.
        try project?.verify()
        guard FileIdentity.executable(selection.executable) == tool else {
            throw LocalSetupError.missingTool(selection.provider)
        }
        try Task.checkCancellation()
        let session = try await service.session(
            projectID: projectID, accountID: account.id,
            scopes: projectID == nil ? ["read", "run"] : ["read", "run", "approve"])
        guard session.endpoint.sameInstance(as: endpoint) else { throw ServiceFailure.changed }
        var editorID: UUID?
        try updateSettings(deviceID: endpoint.deviceID) { settings in
            if restoring, let previous, !settings.accounts.contains(previous) {
                throw LocalSetupError.accountChanged
            }
            if let project {
                guard settings.projects.contains(project) else { throw LocalSetupError.trustRequired }
                try project.verify()
            }
            try settings.remember(account, tool: tool, makeCurrent: makeCurrent)
            if settings.primaryEditorID == nil { settings.primaryEditorID = primaryEditorID }
            editorID = settings.primaryEditorID
        }
        return LocalWorkspace(
            selection: selection, primaryEditorID: editorID, project: project,
            accountID: account.id, accountName: account.name, session: session)
    }
}

package protocol LocalSetupService: Sendable {
    var launch: ServiceLaunch { get }
    func ensure() async throws -> ServiceEndpoint
    func ownerCall(_ method: String, body: Data, instanceID: String) async throws -> Data
    func session(projectID: String?, accountID: String?, scopes: [String]) async throws -> ServiceSession
}

extension LocalService: LocalSetupService {}
