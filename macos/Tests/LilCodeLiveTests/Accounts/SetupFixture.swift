import Foundation
import LilCodeClient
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
            provider: provider, executable: install("bin/\(provider.rawValue)"))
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
    let ready: Bool
    var credential: String?
    let auth: String
    let keyAuth: String
    let keyStatus: String
    let name: String
    let port: Int
    let folder: URL?
    var trusted: Bool?
    let accountID: String
    let projectID: String
    let capabilities: [String]
    var calls: [String] = []
    var sessionProjects: [String?] = []
    private var requestIDs = Set<String>()

    init(
        _ selection: LocalSelection, status: String = "ready", credential: String? = nil,
        trusted: Bool? = nil, device: String = "device", replaced: Bool = false,
        accountID: String = "account-1", projectID: String = "project-1",
        capabilities: [String] = ["conversationAccess"], auth: String = "subscription",
        keyAuth: String = "apiKey", keyStatus: String = "apiKey", name: String? = nil,
        port: Int = 12345, folder: URL? = nil, ready: Bool? = nil
    ) {
        launch = selection.launch
        self.selection = selection
        self.status = status
        self.ready = ready ?? (status == "ready")
        self.credential = credential
        self.auth = auth
        self.keyAuth = keyAuth
        self.keyStatus = keyStatus
        self.name = name ?? "\(selection.provider.title) on this Mac"
        self.port = port
        self.folder = folder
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
            url: URL(string: "http://127.0.0.1:\(port)")!, deviceID: device,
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
        func account(_ state: String) -> [String: String] {
            [
                "accountId": accountID, "agent": agent, "provider": vendor,
                "name": name, "auth": auth, "credentialStatus": state,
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
                let path = try FileIdentity.project(#require(folder)).path
                projects.append(["projectId": projectID, "path": path, "trusted": trusted])
            }
            reply = ["projects": projects]
        case "account.list":
            #expect(request.isEmpty)
            var accounts = [
                [
                    "agent": "fake", "provider": "fake", "name": "Test",
                    "accountId": "a0", "auth": "none", "credentialStatus": "notRequired",
                ],
                [
                    "agent": "opencode", "provider": "openai", "name": "OpenCode",
                    "accountId": "a2", "auth": "apiKey", "credentialStatus": "apiKey",
                ],
                [
                    "agent": "codex", "provider": "openai", "name": "Work",
                    "accountId": "other", "auth": keyAuth, "credentialStatus": keyStatus,
                ],
            ]
            if let credential { accounts.append(account(credential)) }
            reply = ["accounts": accounts]
        case "account.save":
            #expect(request as? [String: String] == ["agent": agent, "name": name, "auth": "subscription"])
            credential = "reauthenticationRequired"
            reply = account("reauthenticationRequired")
        case "account.bind":
            #expect(Set(request.keys) == ["accountId", "connected"])
            #expect(request["accountId"] as? String == accountID)
            #expect(request["connected"] as? Bool == true)
            credential = "localLogin"
            reply = account("localLogin")
        case "agent.inspect":
            let selectedID = selection.keyAccountID ?? accountID
            #expect(request as? [String: String] == ["agent": agent, "accountId": selectedID])
            reply = [
                "agent": agent, "ready": ready, "available": true, "status": status,
                "unexpected": "discard-this-marker",
            ]
        case "project.bind", "project.register":
            if method == "project.bind" {
                #expect(request.removeValue(forKey: "projectId") as? String == projectID)
            }
            #expect(Set(request.keys) == ["path", "trusted"])
            let path = try FileIdentity.project(#require(folder)).path
            #expect(request["path"] as? String == path)
            #expect(request["trusted"] as? Bool == true)
            trusted = true
            reply = ["projectId": projectID]
        default:
            throw ServiceFailure.invalidRequest
        }
        return try JSONSerialization.data(withJSONObject: reply)
    }

    func session(projectID: String?, accountID: String?, scopes: [String]) -> ServiceSession {
        calls.append("session")
        sessionProjects.append(projectID)
        if let projectID {
            #expect(projectID == self.projectID)
            #expect(trusted == true)
        }
        #expect(accountID == (selection.keyAccountID ?? self.accountID))
        let expected = projectID == nil ? ["read", "run"] : ["read", "run", "approve"]
        #expect(scopes == expected)
        return ServiceSession(
            endpoint: endpoint(replaced ? "replacement" : "instance"),
            token: "synthetic-private-value", clientID: "client-1")
    }
}
