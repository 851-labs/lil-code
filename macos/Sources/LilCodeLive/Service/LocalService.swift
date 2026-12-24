import Foundation
import LilCodeClient
import LilCodeSDK

/// One controller per app profile. Windows may leave independently. Neither
/// closing a window nor cancellation of a CLI call requests a server stop.
package actor LocalService {
    package static let bundledHelper = Bundle.main.bundleURL.appending(path: "Contents/Helpers/lil-code")
    package static let defaultProfileURL = LocalInstallation.current.profile

    package nonisolated let launch: ServiceLaunch
    private let helper: ServiceHelper
    private let target: Target
    private let opening = SharedServiceCall<ServiceEndpoint>()
    private var authorizations = [ServiceGrant: SharedServiceCall<ServiceSession>]()
    // The exact request includes the device, project, account and scopes.
    // Across launches the authenticated helper replays its original receipt.
    private var clients = [Data: ServiceSession]()
    private var managed: ServiceEndpoint?
    // A rejected ensure grants no API access. Keep only the instance we saw
    // before that attempt, for a possible explicit stop of our own process.
    private var mismatch: ServiceEndpoint?
    private var active = 0
    private var stopping = false

    enum Target: Sendable {
        case profile(ServiceProfile)
        case external(ExternalService)
    }

    package init(
        helperURL: URL = LocalService.bundledHelper,
        profileURL: URL = LocalService.defaultProfileURL,
        credentials: any ServiceCredentialsStore = KeychainServiceCredentials(),
        launch: ServiceLaunch = .init()
    ) {
        self.init(
            helper: ServiceHelper(url: helperURL),
            target: .profile(ServiceProfile(url: profileURL, store: credentials)), launch: launch)
    }

    package init(helperURL: URL = LocalService.bundledHelper, externalURL: URL, deviceID: String, token: String) {
        self.init(
            helper: ServiceHelper(url: helperURL),
            target: .external(ExternalService(url: externalURL, deviceId: deviceID, token: token)))
    }

    init(helper: ServiceHelper, target: Target, launch: ServiceLaunch = .init()) {
        self.helper = helper
        self.target = target
        self.launch = launch
    }

    package func discover() async throws -> ServiceStatus {
        try Task.checkCancellation()
        switch target {
        case .external(let host):
            return .external(try await host.check(ensuring: false, helper: helper))
        case .profile(let profile):
            try profile.checkPath()
            let data = try await helper.invoke(["discover", "--profile", profile.url.path], Data())
            let report = try ServiceReport.read(data)
            switch report.state {
            case "vacant": return .vacant
            case "stale": return .stale
            case "starting": return .starting
            case "occupied": return .occupied
            case "ready":
                let endpoint = try report.endpoint(external: false, ensuring: false)
                try profile.checkDevice(endpoint.deviceID)
                return .ready(endpoint)
            default: throw ServiceFailure.invalidResponse
            }
        }
    }

    package func ensure() async throws -> ServiceEndpoint {
        try begin()
        defer { finish() }
        return try await opening.value { try await self.connect() }
    }

    private func connect() async throws -> ServiceEndpoint {
        mismatch = nil
        let profile: ServiceProfile
        switch target {
        case .external(let host): return try await host.check(ensuring: true, helper: helper)
        case .profile(let managed): profile = managed
        }
        // A new attempt always rediscovers, including after an uncertain
        // launch. The CLI alone can repair a stale socket under both locks.
        let observed = try await discover()
        let launchAllowed: Bool
        switch observed {
        case .occupied: throw ServiceFailure.occupied
        case .vacant, .stale: launchAllowed = true
        case .ready, .starting: launchAllowed = false
        case .external: throw ServiceFailure.denied
        }
        let arguments = try ["ensure", "--profile", profile.url.path] + launch.arguments()
        let keys = try profile.load(allowCreation: observed == .vacant)
        let auth = ServiceProfile.Credentials(
            controlKey: keys.controlKey, passphrase: launchAllowed ? keys.passphrase : nil)
        try Task.checkCancellation()
        let data: Data
        do {
            data = try await helper.invoke(arguments, privateLine(auth))
        } catch ServiceFailure.configurationMismatch {
            try Task.checkCancellation()
            if case .ready(let before) = observed { mismatch = before }
            throw ServiceFailure.configurationMismatch
        }
        try Task.checkCancellation()
        let ready = try ServiceReport.read(data).endpoint(external: false, ensuring: true)
        if !launchAllowed && ready.started { throw ServiceFailure.changed }
        if case .ready(let before) = observed, before != ready { throw ServiceFailure.changed }
        try profile.remember(ready)
        try Task.checkCancellation()
        managed = ready
        return ready
    }

    package func session(
        projectID: String? = nil, accountID: String? = nil, scopes: [String] = ["read"]
    ) async throws -> ServiceSession {
        try begin()
        defer { finish() }
        let grant = try ServiceGrant(projectID: projectID, accountID: accountID, scopes: scopes)
        let request = authorizations[grant] ?? SharedServiceCall<ServiceSession>()
        authorizations[grant] = request
        return try await request.value { try await self.authorize(grant) }
    }

    private func authorize(_ grant: ServiceGrant) async throws -> ServiceSession {
        let endpoint = try await ensure()
        if case .external(let host) = target {
            // Credentials for an external host are supplied by its owner.
            // The caller checks the actual grant, never the requested one.
            return ServiceSession(endpoint: endpoint, token: host.token, clientID: nil)
        }
        guard let instance = endpoint.instanceID else { throw ServiceFailure.denied }
        _ = try owner(instance)
        let body = try grant.body(deviceID: endpoint.deviceID)
        if let client = clients[body] {
            return ServiceSession(endpoint: endpoint, token: client.token, clientID: client.clientID)
        }
        let response = try await api("client.issue", body: body, instanceID: instance)
        let client = try grant.session(response, endpoint: endpoint)
        clients[body] = client
        return client
    }

    /// A fresh process may meet a helper that an earlier version launched.
    /// Discovery alone gives no control. Check the persisted launch receipt
    /// before offering the button and again before sending the stop.
    struct SetupStop: Sendable {
        let endpoint: ServiceEndpoint
        fileprivate let configurationMismatch: Bool
    }

    func setupStop(after error: Error) async -> SetupStop? {
        let candidate: ServiceEndpoint?
        let differentOptions: Bool
        switch error {
        case ServiceFailure.configurationMismatch:
            candidate = mismatch
            differentOptions = true
        case LocalSetupError.conversationAccessUnsupported(let checked):
            guard managed == checked else { return nil }
            candidate = checked
            differentOptions = false
        default: return nil
        }
        guard !stopping, active == 0, case .profile(let profile) = target,
            let candidate, candidate.instanceID != nil,
            (try? profile.requireOwnership(candidate)) != nil,
            case .ready(let current) = try? await discover(), current.sameInstance(as: candidate)
        else { return nil }
        return SetupStop(endpoint: candidate, configurationMismatch: differentOptions)
    }

    func stopForSetup(_ request: SetupStop) async throws {
        guard case .profile(let profile) = target else { throw ServiceFailure.denied }
        let candidate = request.configurationMismatch ? mismatch : managed
        guard candidate == request.endpoint else { throw ServiceFailure.changed }
        try await stop(profile: profile, endpoint: request.endpoint)
    }

    package func stop(instanceID: String) async throws {
        try Task.checkCancellation()
        guard !stopping, active == 0 else { throw ServiceFailure.busy }
        let (profile, endpoint) = try owner(instanceID)
        try await stop(profile: profile, endpoint: endpoint)
    }

    /// The server rechecks both the instance and active work atomically at admission.
    private func stop(profile: ServiceProfile, endpoint: ServiceEndpoint) async throws {
        try Task.checkCancellation()
        guard !stopping, active == 0 else { throw ServiceFailure.busy }
        guard let instanceID = endpoint.instanceID else { throw ServiceFailure.denied }
        stopping = true
        defer { stopping = false }
        guard case .ready(let current) = try await discover(), current.sameInstance(as: endpoint)
        else { throw ServiceFailure.changed }
        try profile.requireOwnership(endpoint)
        let auth = try profile.controlLine()
        try Task.checkCancellation()
        let data = try await helper.invoke(
            ["stop", "--profile", profile.url.path, "--instance", instanceID], auth)
        guard try ServiceReport.read(data).state == "stopped" else { throw ServiceFailure.invalidResponse }
        managed = nil
        mismatch = nil
    }

    private func begin() throws {
        try Task.checkCancellation()
        guard !stopping else { throw ServiceFailure.busy }
        active += 1
    }

    private func finish() {
        active -= 1
        if active == 0 { authorizations.removeAll() }
    }

    private func owner(_ instanceID: String) throws -> (ServiceProfile, ServiceEndpoint) {
        guard case .profile(let profile) = target, let managed else { throw ServiceFailure.denied }
        guard managed.instanceID == instanceID else { throw ServiceFailure.changed }
        try profile.checkPath()
        return (profile, managed)
    }

    private func api(_ method: String, body: Data, instanceID: String) async throws -> Data {
        let (profile, _) = try owner(instanceID)
        guard body.count <= 1 << 20 else { throw ServiceFailure.invalidRequest }
        let args = ["api", "--profile", profile.url.path, "--instance", instanceID, "call", method, "-"]
        let input = try profile.controlLine() + body
        try Task.checkCancellation()
        let response = try await helper.invoke(args, input)
        try Task.checkCancellation()
        _ = try owner(instanceID)
        return response
    }
}

extension LocalService {
    /// Prepared before the secure sheet opens. This value only identifies the
    /// destination and a new public label. It never holds the key.
    struct NewKeyAccount: Sendable {
        fileprivate let instance: String
        fileprivate let requestID = UUID()
        let provider: LocalProvider
        let name: String
    }

    func prepareKeyAccount(for provider: LocalProvider) async throws -> NewKeyAccount {
        guard provider.supportsKey else { throw LocalSetupError.keyAccountUnavailable }
        guard case .profile = target, launch.providerNetwork, let tool = launch[provider],
            FileIdentity.executable(tool) != nil
        else { throw LocalSetupError.missingTool(provider) }
        let endpoint = try await ensure()
        guard let instance = endpoint.instanceID else { throw ServiceFailure.denied }
        let (profile, _) = try owner(instance)
        try profile.requireOwnership(endpoint)
        let setup = SetupOwner(service: self, instanceID: instance)
        try await setup.requireConversationAccess(on: endpoint)
        let label = try await setup.nextKeyLabel(for: provider)
        return NewKeyAccount(instance: instance, provider: provider, name: label)
    }

    /// The only path that accepts a portable credential. Never accept an
    /// account ID, arbitrary method or caller-supplied JSON on this path.
    func addKeyAccount(_ destination: NewKeyAccount, key: Data) async throws -> LocalKeyAccount {
        try begin()
        defer { finish() }
        guard (1...4096).contains(key.count), key.allSatisfy({ (33...126).contains($0) }) else {
            throw ServiceFailure.invalidRequest
        }
        let (profile, endpoint) = try owner(destination.instance)
        try profile.requireOwnership(endpoint)
        guard case .ready(let current) = try await discover(), current.instanceID == destination.instance,
            current.deviceID == endpoint.deviceID, current.url == endpoint.url
        else { throw ServiceFailure.changed }
        try Task.checkCancellation()
        let body = try JSONEncoder().encode([
            "agent": destination.provider.rawValue, "name": destination.name,
            "requestId": destination.requestID.uuidString,
            "auth": "apiKey", "credential": String(decoding: key, as: UTF8.self),
        ])
        let data = try await api("account.save", body: body, instanceID: destination.instance)
        guard let result = try? JSONDecoder().decode(SetupOwner.Account.self, from: data),
            result.matches(destination.provider), result.name == destination.name, !result.accountId.isEmpty,
            result.auth == "apiKey", result.credentialStatus == "apiKey"
        else { throw ServiceFailure.invalidResponse }
        return LocalKeyAccount(id: result.accountId, name: destination.name)
    }

    /// No unrestricted management API and no export of an owner bearer.
    package func ownerCall(_ method: String, body: Data, instanceID: String) async throws -> Data {
        try begin()
        defer { finish() }
        try ServiceSetup.validate(method, body: body)
        return try await api(method, body: body, instanceID: instanceID)
    }

    /// Native project decisions require the owner on the execution host.
    /// Check the local binding, then match the scoped client's latest pending
    /// action against the entire review the user confirmed. No fallback.
    func nativeApproval(
        in workspace: WorkspaceAccess, decision: LilCodeAPI.ApprovalDecision, shown: ApprovalReview
    ) async throws {
        guard workspace.service === self, workspace.isSubscription, let project = workspace.scope.projectID,
            let instance = workspace.session.endpoint.instanceID
        else { throw ServiceFailure.denied }
        try begin()
        defer { finish() }
        let (_, endpoint) = try owner(instance)
        let original = workspace.session.endpoint
        guard endpoint.deviceID == workspace.scope.deviceID, endpoint.deviceID == original.deviceID,
            endpoint.url == original.url, endpoint.version == original.version
        else {
            throw ServiceFailure.changed
        }
        let scope = NativeScope(
            projectID: project, accountID: workspace.scope.accountID, agent: workspace.agent,
            isSubscription: true)
        let accounts = try await api("account.list", body: Data("{}".utf8), instanceID: instance)
        try scope.checkAccount(accounts)
        let request = try await workspace.verifiedDecision(decision, shown: shown)
        try await request.sendNativeApproval { bytes in
            try await self.api("approval.respond", body: bytes, instanceID: instance)
        }
    }

    /// Only the owner may start a subscription or change a turn's access.
    /// Verify the exact billing method, account and host on every attempt.
    package func nativeStart(
        method: String, body: Data, instanceID: String, projectID: String?, accountID: String, agent: String,
        isSubscription: Bool
    ) async throws -> Data {
        try begin()
        defer { finish() }
        let (_, endpoint) = try owner(instanceID)
        let scope = NativeScope(
            projectID: projectID, accountID: accountID, agent: agent, isSubscription: isSubscription)
        if let threadID = try scope.followUp(method: method, body: body) {
            struct Latest: Encodable {
                let threadId: String
                let limit = 1
            }
            let request = try JSONEncoder().encode(Latest(threadId: threadID))
            let snapshot = try await api("thread.read", body: request, instanceID: instanceID)
            try scope.checkThread(snapshot, threadID: threadID, ownerID: endpoint.deviceID)
        }
        let accounts = try await api("account.list", body: Data("{}".utf8), instanceID: instanceID)
        try scope.checkAccount(accounts)
        return try await api(method, body: body, instanceID: instanceID)
    }
}
