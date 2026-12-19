import Foundation
import Testing

@testable import LilCodeLive

struct SetupFixture {
    let root = URL.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
    var home: URL { root.appending(path: "home") }
    var project: URL { root.appending(path: "My project") }
    var setup: LocalSetup { LocalSetup(settingsURL: root.appending(path: "settings/Workspace.json")) }

    init() throws {
        try FileManager.default.createDirectory(at: project, withIntermediateDirectories: true)
    }

    func remove() { try? FileManager.default.removeItem(at: root) }

    // Stand-ins must be native executables, but discovery never runs them.
    func install(_ path: String) throws -> URL {
        let file = root.appending(path: path)
        let manager = FileManager.default
        try manager.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try manager.copyItem(at: URL(filePath: "/usr/bin/true"), to: file)
        try manager.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
        return file
    }

    func selection(_ provider: LocalProvider = .codex) throws -> LocalSelection {
        try LocalSelection(
            provider: provider, executable: install("bin/\(provider.rawValue)"), project: project)
    }
}

/// All network, CLI diagnostics and profile state stay on this test actor.
/// Check the exact management calls including omissions on account.save.
actor SetupPeer: LocalSetupService {
    nonisolated let launch: ServiceLaunch
    let selection: LocalSelection
    let device: String
    let replaced: Bool
    let status: String
    let credential: String?
    let trusted: Bool?
    let accountID: String
    let projectID: String
    let capabilities: [String]
    var calls: [String] = []
    private var requestIDs = Set<String>()

    init(
        _ selection: LocalSelection, status: String = "ready", credential: String? = nil,
        trusted: Bool? = nil, device: String = "device", replaced: Bool = false,
        accountID: String = "account-1", projectID: String = "project-1", capabilities: [String] = []
    ) {
        launch = selection.launch
        self.selection = selection
        self.status = status
        self.credential = credential
        self.trusted = trusted
        self.device = device
        self.replaced = replaced
        self.accountID = accountID
        self.projectID = projectID
        self.capabilities = capabilities
    }

    func ensure() -> ServiceEndpoint {
        endpoint("instance")
    }

    private func endpoint(_ instance: String) -> ServiceEndpoint {
        ServiceEndpoint(
            url: URL(string: "http://127.0.0.1:12345")!, deviceID: device,
            instanceID: instance, version: 1, started: false)
    }

    func ownerCall(_ method: String, body: Data, instanceID: String) throws -> Data {
        #expect(instanceID == "instance")
        calls.append(method)
        var request = try #require(JSONSerialization.jsonObject(with: body) as? [String: Any])
        if ["account.save", "account.bind", "project.register", "project.bind"].contains(method) {
            let requestID = try #require(request.removeValue(forKey: "requestId") as? String)
            #expect(UUID(uuidString: requestID) != nil)
            #expect(requestIDs.insert(requestID).inserted)
        }
        let agent = selection.provider.rawValue
        let vendor = selection.provider == .codex ? "openai" : "anthropic"
        let name = "\(selection.provider.title) on this Mac"
        let path = try FileIdentity.project(selection.project).path
        func account(_ state: String) -> [String: String] {
            [
                "accountId": accountID, "agent": agent, "provider": vendor,
                "name": name, "credentialStatus": state,
            ]
        }
        let reply: [String: Any]
        switch method {
        case "server.hello":
            #expect(request.isEmpty)
            reply = ["deviceId": device, "version": 1, "capabilities": capabilities]
        case "project.list":
            #expect(request.isEmpty)
            var projects: [[String: Any]] = [["projectId": "remote", "trusted": false]]
            if let trusted {
                projects.append(["projectId": projectID, "path": path, "trusted": trusted])
            }
            reply = ["projects": projects]
        case "account.list":
            #expect(request.isEmpty)
            var accounts = [
                [
                    "agent": "fake", "provider": "fake", "name": "Test",
                    "accountId": "a0", "credentialStatus": "notRequired",
                ],
                [
                    "agent": "opencode", "provider": "openai", "name": "OpenCode",
                    "accountId": "a2", "credentialStatus": "apiKey",
                ],
                [
                    "agent": "codex", "provider": "openai", "name": "Work",
                    "accountId": "other", "credentialStatus": "apiKey",
                ],
            ]
            if let credential { accounts.append(account(credential)) }
            reply = ["accounts": accounts]
        case "account.save":
            #expect(request as? [String: String] == ["agent": agent, "name": name])
            reply = account("reauthenticationRequired")
        case "account.bind":
            #expect(Set(request.keys) == ["accountId", "connected"])
            #expect(request["accountId"] as? String == accountID)
            #expect(request["connected"] as? Bool == true)
            reply = account("localLogin")
        case "agent.inspect":
            let selectedID = selection.keyAccountID ?? accountID
            #expect(request as? [String: String] == ["agent": agent, "accountId": selectedID])
            reply = [
                "agent": agent, "ready": status == "ready", "available": true, "status": status,
                "unexpected": "discard-this-marker",
            ]
        case "project.bind", "project.register":
            if method == "project.bind" {
                #expect(request.removeValue(forKey: "projectId") as? String == projectID)
            }
            #expect(Set(request.keys) == ["path", "trusted"])
            #expect(request["path"] as? String == path)
            #expect(request["trusted"] as? Bool == true)
            reply = ["projectId": projectID]
        default:
            throw ServiceFailure.invalidRequest
        }
        return try JSONSerialization.data(withJSONObject: reply)
    }

    func session(projectID: String?, accountID: String?, scopes: [String]) -> ServiceSession {
        calls.append("session")
        #expect(projectID == self.projectID)
        #expect(accountID == (selection.keyAccountID ?? self.accountID))
        let expected = selection.mode == .chat ? ["read", "run"] : ["read", "run", "approve"]
        #expect(scopes == expected)
        return ServiceSession(
            endpoint: endpoint(replaced ? "replacement" : "instance"),
            token: "synthetic-private-value", clientID: "client-1")
    }
}
