import Foundation

package struct LocalSetup: Sendable {
    let settingsURL: URL

    package init(settingsURL: URL = LocalSetup.defaultSettingsURL) {
        self.settingsURL = settingsURL
    }

    package static var defaultSettingsURL: URL {
        URL.applicationSupportDirectory.appending(path: "Lil Code/Workspace.json")
    }

    /// Discovery never starts an executable or queries login state.
    package func detect() -> [LocalProvider: URL] {
        ProviderSearch().detect()
    }

    package func saved() throws -> LocalSelection? {
        try readSettings()?.selection
    }

    /// Called only after an explicit request to list existing coding accounts.
    package func keyAccounts(using service: any LocalSetupService) async throws -> [LocalKeyAccount] {
        try Task.checkCancellation()
        guard let codex = service.launch.codex, FileIdentity.executable(codex) != nil,
            service.launch.providerNetwork
        else { throw LocalSetupError.missingTool(.codex) }
        let endpoint = try await service.ensure()
        guard let instanceID = endpoint.instanceID else { throw ServiceFailure.denied }
        return try await SetupOwner(service: service, instanceID: instanceID).keyAccounts()
    }

    /// Set trustingProject only for a user-confirmed selection. Reopening
    /// must never grant trust, reconnect a revoked login or create a project.
    package func connect(
        _ selection: LocalSelection, using service: any LocalSetupService, trustingProject: Bool
    ) async throws -> LocalWorkspace {
        try Task.checkCancellation()
        guard selection.launch == service.launch else { throw ServiceFailure.configurationMismatch }
        guard let tool = FileIdentity.executable(selection.executable) else {
            throw LocalSetupError.missingTool(selection.provider)
        }
        guard selection.isValid else {
            throw LocalSetupError.keyAccountUnavailable
        }
        let folder = try FileIdentity.project(selection.project)
        let saved: LocalSettings?
        if trustingProject {
            saved = nil
        } else {
            guard let previous = try readSettings(), previous.selection == selection,
                previous.folder == folder.identity
            else { throw LocalSetupError.trustRequired }
            guard previous.tool == tool else { throw LocalSetupError.missingTool(selection.provider) }
            saved = previous
        }

        let endpoint = try await service.ensure()
        guard let instanceID = endpoint.instanceID else { throw ServiceFailure.denied }
        if let saved, saved.deviceID != endpoint.deviceID { throw LocalSetupError.trustRequired }
        let owner = SetupOwner(service: service, instanceID: instanceID)
        if selection.mode == .subscriptionProject {
            try await owner.requireProjectSupport(for: selection.provider, on: endpoint)
        }
        let project = try await owner.project(at: folder.path, restoring: saved?.projectID)
        let accountID: String
        let accountName: String
        if let keyID = selection.keyAccountID {
            guard saved == nil || saved?.accountID == keyID,
                let account = try await owner.keyAccounts().first(where: { $0.id == keyID })
            else { throw LocalSetupError.keyAccountUnavailable }
            accountID = keyID
            accountName = account.name.hasPrefix("Codex API ") ? account.name : "API · " + account.name
        } else {
            accountID = try await owner.account(for: selection.provider, restoring: saved?.accountID)
            accountName = selection.provider.loginTitle
        }
        try await owner.inspect(selection.provider, accountID: accountID, usingKey: selection.keyAccountID != nil)

        // Verify the chosen login or local key configuration before granting trust.
        guard try FileIdentity.project(selection.project).identity == folder.identity else {
            throw LocalSetupError.trustRequired
        }
        guard FileIdentity.executable(selection.executable) == tool else {
            throw LocalSetupError.missingTool(selection.provider)
        }
        let projectID: String
        if let saved {
            projectID = saved.projectID
        } else {
            projectID = try await owner.trust(path: folder.path, projectID: project)
        }

        // turn.cancel needs run. Only an owner can start a native login turn.
        try Task.checkCancellation()
        let session = try await service.session(
            projectID: projectID, accountID: accountID,
            scopes: selection.mode.scopes)
        try Task.checkCancellation()
        guard session.endpoint.deviceID == endpoint.deviceID, session.endpoint.instanceID == instanceID,
            session.endpoint.url == endpoint.url
        else { throw ServiceFailure.changed }
        if trustingProject {
            try save(
                LocalSettings(
                    selection: selection, deviceID: endpoint.deviceID, projectID: projectID,
                    accountID: accountID, folder: folder.identity, tool: tool))
        }
        return LocalWorkspace(
            selection: selection, projectID: projectID, accountID: accountID, accountName: accountName,
            session: session)
    }
}

package protocol LocalSetupService: Sendable {
    var launch: ServiceLaunch { get }
    func ensure() async throws -> ServiceEndpoint
    func ownerCall(_ method: String, body: Data, instanceID: String) async throws -> Data
    func session(projectID: String?, accountID: String?, scopes: [String]) async throws -> ServiceSession
}

extension LocalService: LocalSetupService {}
