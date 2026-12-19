import Foundation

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
    func requireProjectSupport(for provider: LocalProvider, on endpoint: ServiceEndpoint) async throws {
        struct Hello: Decodable {
            let deviceId: String
            let version: Int
            let capabilities: Set<String>?
        }
        let hello: Hello = try await call("server.hello", [String: String]())
        guard hello.deviceId == endpoint.deviceID, hello.version == endpoint.version else {
            throw ServiceFailure.changed
        }
        guard hello.capabilities?.contains(provider.projectCapability) == true else {
            throw LocalSetupError.projectsUnsupported(provider, endpoint)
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
        let matches = list.projects.filter { $0.path == path }
        guard matches.count <= 1, matches.first?.projectId.isEmpty != true else {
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

    private struct Account: Decodable {
        let accountId: String
        let agent: String
        let provider: String
        let name: String
        let credentialStatus: String

        func matches(_ choice: LocalProvider) -> Bool {
            agent == choice.rawValue && provider == (choice == .codex ? "openai" : "anthropic")
        }
    }

    private func accounts() async throws -> [Account] {
        struct List: Decodable { let accounts: [Account] }
        let list: List = try await call("account.list", [String: String]())
        let ids = Set(list.accounts.map(\.accountId))
        guard !ids.contains(""), ids.count == list.accounts.count else { throw ServiceFailure.invalidResponse }
        return list.accounts
    }

    func nextCodexLabel() async throws -> String {
        // Keep free-form text out of the public account label on the key form.
        let names = Set(try await accounts().filter { $0.agent == "codex" }.map { $0.name.lowercased() })
        var index = 1
        while names.contains("codex api \(index)") { index += 1 }
        return "Codex API \(index)"
    }

    func keyAccounts() async throws -> [LocalKeyAccount] {
        try await accounts().compactMap {
            guard $0.matches(.codex), $0.credentialStatus == "apiKey", !$0.name.isEmpty else { return nil }
            return LocalKeyAccount(id: $0.accountId, name: $0.name)
        }
    }

    func account(for provider: LocalProvider, restoring expectedID: String?) async throws -> String {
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
            guard !local.accountId.isEmpty, expectedID == nil || local.accountId == expectedID else {
                throw LocalSetupError.accountChanged
            }
            return local.accountId
        }
        guard expectedID == nil else { throw LocalSetupError.accountChanged }

        // A provider can have many shared accounts, including ones with API
        // keys. Only resume setup of our specifically named unbound account.
        let name = "\(provider.title) on this Mac"
        let account: Account
        if let existing = matching.first(where: { $0.name == name }) {
            account = existing
        } else {
            account = try await call(
                "account.save",
                ["requestId": UUID().uuidString, "agent": provider.rawValue, "name": name])
        }
        guard account.matches(provider), account.name == name, !account.accountId.isEmpty,
            account.credentialStatus == "reauthenticationRequired"
        else { throw LocalSetupError.accountChanged }
        let result: Account = try await call("account.bind", Bind(accountId: account.accountId))
        guard result.accountId == account.accountId, result.matches(provider),
            result.credentialStatus == "localLogin"
        else { throw LocalSetupError.accountChanged }
        return result.accountId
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
