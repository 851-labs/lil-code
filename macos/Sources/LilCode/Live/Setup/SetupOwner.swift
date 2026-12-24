import Foundation
import LilCodeClient

/// The owner channel is used only for setup. Read receipts before creating
/// anything, including after an interrupted attempt with an uncertain outcome.
struct SetupOwner {
    let service: any LocalSetupService
    let instanceID: String

    private func call<Output: Decodable>(_ method: String, _ request: some Encodable) async throws -> Output {
        try Task.checkCancellation()
        let body = try JSONEncoder().encode(request)
        let reply = try await service.ownerCall(method, body: body, instanceID: instanceID)
        try Task.checkCancellation()
        guard let result = try? JSONDecoder().decode(Output.self, from: reply) else {
            throw ServiceFailure.invalidResponse
        }
        return result
    }

    /// Reject older hosts before registering a project or binding an account.
    func requireConversationAccess(on endpoint: ServiceEndpoint) async throws {
        struct Hello: Decodable {
            let deviceId: String
            let version: Int
            let capabilities: Set<String>?
        }
        let hello: Hello = try await call("server.hello", [String: String]())
        guard hello.deviceId == endpoint.deviceID, hello.version == endpoint.version else {
            throw ServiceFailure.changed
        }
        guard hello.capabilities?.contains("conversationAccess") == true else {
            throw LocalSetupError.conversationAccessUnsupported(endpoint)
        }
    }

    func project(at path: String, restoring expectedID: String?) async throws -> String? {
        struct List: Decodable {
            struct Project: Decodable {
                let projectId: String
                let path: String?
                let trusted: Bool
            }
            let projects: [Project]
        }
        let list: List = try await call("project.list", [String: String]())
        let ids = Set(list.projects.map(\.projectId))
        guard !ids.contains(""), ids.count == list.projects.count else { throw ServiceFailure.invalidResponse }
        let matches = list.projects.filter { $0.path == path }
        // Swift strings compare equivalent Unicode spellings as equal.
        // Require the exact bytes that realpath and the server confirmed.
        guard matches.count <= 1, matches.first?.path?.utf8.elementsEqual(path.utf8) != false else {
            throw LocalSetupError.trustRequired
        }
        if let expectedID {
            guard let current = matches.first, current.projectId == expectedID, current.trusted else {
                throw LocalSetupError.trustRequired
            }
        }
        return matches.first?.projectId
    }

    func trust(path: String, projectID: String?) async throws -> String {
        struct Trust: Encodable {
            let requestId = UUID().uuidString
            let projectId: String?
            let path: String
            let trusted = true
        }
        struct Receipt: Decodable { let projectId: String }

        let result: Receipt = try await call(
            projectID == nil ? "project.register" : "project.bind",
            Trust(projectId: projectID, path: path))
        guard !result.projectId.isEmpty, projectID == nil || projectID == result.projectId else {
            throw ServiceFailure.invalidResponse
        }
        return result.projectId
    }

    struct Account: Decodable, Sendable {
        let accountId: String
        let agent: String
        let provider: String
        let name: String
        let auth: String
        let credentialStatus: String

        func matches(_ choice: LocalProvider) -> Bool {
            agent == choice.rawValue && provider == (choice == .claude ? "anthropic" : "openai")
        }
    }

    private func accounts() async throws -> [Account] {
        struct List: Decodable { let accounts: [Account] }
        let list: List = try await call("account.list", [String: String]())
        let ids = Set(list.accounts.map(\.accountId))
        guard !ids.contains(""), ids.count == list.accounts.count else { throw ServiceFailure.invalidResponse }
        return list.accounts
    }

    func nextKeyLabel(for provider: LocalProvider) async throws -> String {
        // Keep free-form text out of the public account label on the key form.
        guard provider.supportsKey else { throw LocalSetupError.keyAccountUnavailable }
        let names = Set(try await accounts().filter { $0.matches(provider) }.map { $0.name.lowercased() })
        let prefix = provider.title + " API "
        var index = 1
        while names.contains(prefix.lowercased() + String(index)) { index += 1 }
        return prefix + String(index)
    }

    func keyAccounts(for provider: LocalProvider) async throws -> [LocalKeyAccount] {
        guard provider.supportsKey else { throw LocalSetupError.keyAccountUnavailable }
        return try await accounts().compactMap {
            guard $0.matches(provider), $0.auth == "apiKey", $0.credentialStatus == "apiKey", !$0.name.isEmpty
            else { return nil }
            return LocalKeyAccount(id: $0.accountId, name: $0.name)
        }
    }

    func account(for selection: LocalSelection, savedID: String?, restoring: Bool) async throws -> LocalAccount {
        let provider = selection.provider
        if let keyID = selection.keyAccountID {
            guard !restoring || savedID == keyID,
                let key = try await keyAccounts(for: provider).first(where: { $0.id == keyID })
            else { throw LocalSetupError.keyAccountUnavailable }
            return LocalAccount(id: key.id, name: key.name, selection: selection)
        }
        guard provider.supportsSubscription else { throw LocalSetupError.keyAccountUnavailable }
        let account = try await subscription(for: provider, savedID: savedID, restoring: restoring)
        return LocalAccount(id: account.accountId, name: account.name, selection: selection)
    }

    private func subscription(for provider: LocalProvider, savedID: String?, restoring: Bool) async throws
        -> Account
    {
        struct Bind: Encodable {
            let requestId = UUID().uuidString
            let accountId: String
            let connected = true
        }

        let matching = try await accounts().filter { $0.matches(provider) }
        let bound = matching.filter { $0.credentialStatus == "localLogin" }
        guard bound.count <= 1, !matching.contains(where: { $0.credentialStatus == "credentialConflict" }) else {
            throw LocalSetupError.accountChanged
        }
        if let local = bound.first {
            guard local.auth == "subscription", !local.name.isEmpty,
                !restoring || local.accountId == savedID
            else { throw LocalSetupError.accountChanged }
            return local
        }
        guard !restoring else { throw LocalSetupError.accountChanged }

        // Reconnect an explicitly chosen saved profile by ID, even if it was
        // renamed. A first connection may resume this Mac's unfinished setup.
        let previous = matching.first { $0.accountId == savedID }
        let name = previous?.name ?? "\(provider.title) on this Mac"
        let candidates = matching.filter { $0.name == name }
        guard !name.isEmpty, candidates.count <= 1 else { throw LocalSetupError.accountChanged }
        let account: Account
        if let existing = candidates.first {
            account = existing
        } else {
            account = try await call(
                "account.save",
                ["requestId": UUID().uuidString, "agent": provider.rawValue, "name": name, "auth": "subscription"])
        }
        guard account.matches(provider), account.name == name, !account.accountId.isEmpty,
            account.auth == "subscription", account.credentialStatus == "reauthenticationRequired"
        else { throw LocalSetupError.accountChanged }
        let result: Account = try await call("account.bind", Bind(accountId: account.accountId))
        guard result.accountId == account.accountId, result.matches(provider), result.name == name,
            result.auth == "subscription", result.credentialStatus == "localLogin"
        else { throw LocalSetupError.accountChanged }
        return result
    }

    func inspect(_ provider: LocalProvider, accountID: String, usingKey: Bool) async throws {
        struct Inspection: Decodable {
            let agent: String
            let available: Bool
            let ready: Bool
            let status: String
        }
        let report: Inspection = try await call(
            "agent.inspect", ["agent": provider.rawValue, "accountId": accountID])
        guard report.agent == provider.rawValue else { throw ServiceFailure.invalidResponse }
        switch report.status {
        case "notConfigured", "invalidExecutable", "unsupportedPlatform":
            throw LocalSetupError.missingTool(provider)
        case "keyConfigured" where usingKey && report.available && !report.ready:
            // The server confirms local configuration only. A provider
            // billing request must never be used to validate the key here.
            return
        case _ where usingKey:
            throw LocalSetupError.keyAccountUnavailable
        case "ready" where report.ready && report.available:
            return
        case "reauthenticationRequired", "accountRequired":
            throw LocalSetupError.signInRequired(provider)
        case "keyConfigured", "credentialConflict":
            throw LocalSetupError.accountChanged
        default:
            throw LocalSetupError.inspectionFailed(provider)
        }
    }
}
