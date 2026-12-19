import Foundation

package enum LocalProvider: String, CaseIterable, Codable, Sendable {
    case codex, claude

    var projectCapability: String {
        switch self {
        case .codex: "codexSubscriptionProjects"
        case .claude: "claudeSubscriptionProjects"
        }
    }

    var loginTitle: String { self == .codex ? "ChatGPT" : "Claude Code" }

    package var title: String {
        switch self {
        case .codex: "Codex"
        case .claude: "Claude Code"
        }
    }
}

/// Only owner-provided public metadata, never a credential or a fingerprint.
package struct LocalKeyAccount: Identifiable, Equatable, Sendable {
    package let id: String
    package let name: String

    package init(id: String, name: String) {
        self.id = id
        self.name = name
    }
}

/// The choice is bound to both the kind of credential and the access granted.
/// A subscription never implies that the user chose to expose a project.
enum WorkspaceMode: String, Codable, Sendable {
    case chat, subscriptionProject, apiProject

    var isSubscription: Bool { self != .apiProject }
    var isCoding: Bool { self != .chat }
    var scopes: [String] { isCoding ? ["read", "run", "approve"] : ["read", "run"] }
}

/// Keep the launch options stable when switching between installed tools.
/// Only the selected provider gets an account binding or a sign-in check.
package struct LocalSelection: Codable, Equatable, Sendable {
    package let provider: LocalProvider
    package let executable: URL
    package let project: URL
    package let keyAccountID: String?
    private let otherExecutable: URL?
    let mode: WorkspaceMode

    private enum CodingKeys: String, CodingKey {
        case provider, executable, project, keyAccountID, otherExecutable, mode
    }

    package init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        provider = try values.decode(LocalProvider.self, forKey: .provider)
        executable = try values.decode(URL.self, forKey: .executable)
        project = try values.decode(URL.self, forKey: .project)
        keyAccountID = try values.decodeIfPresent(String.self, forKey: .keyAccountID)
        otherExecutable = try values.decodeIfPresent(URL.self, forKey: .otherExecutable)
        // A subscription saved before mode existed was always isolated chat.
        mode =
            values.contains(.mode)
            ? try values.decode(WorkspaceMode.self, forKey: .mode)
            : (keyAccountID == nil ? .chat : .apiProject)
        guard isValid else { throw LocalSetupError.settingsUnavailable }
    }

    var isValid: Bool {
        switch mode {
        case .chat, .subscriptionProject: keyAccountID == nil
        case .apiProject: provider == .codex && keyAccountID?.isEmpty == false
        }
    }

    package init(
        provider: LocalProvider, executable: URL, project: URL, detected: [LocalProvider: URL] = [:],
        keyAccountID: String? = nil, projectSubscription: Bool = false
    ) {
        self.provider = provider
        self.executable = executable
        self.project = project
        self.keyAccountID = keyAccountID
        mode = projectSubscription ? .subscriptionProject : (keyAccountID == nil ? .chat : .apiProject)
        otherExecutable = detected[provider == .codex ? .claude : .codex]
    }

    package var launch: ServiceLaunch {
        ServiceLaunch(
            codex: provider == .codex ? executable : otherExecutable,
            claude: provider == .claude ? executable : otherExecutable,
            providerNetwork: true
        )
    }
}

package struct LocalWorkspace: Sendable {
    package let selection: LocalSelection
    package let projectID: String
    package let accountID: String
    package let accountName: String
    package let session: ServiceSession
}

package enum LocalSetupError: Error, Equatable, LocalizedError {
    case missingTool(LocalProvider)
    case signInRequired(LocalProvider)
    case inspectionFailed(LocalProvider)
    case projectsUnsupported(LocalProvider, ServiceEndpoint)
    case invalidProject, trustRequired, accountChanged, keyAccountUnavailable, settingsUnavailable

    package var errorDescription: String? {
        switch self {
        case .missingTool(.codex):
            "Choose a trusted native Codex executable installed on this Mac."
        case .missingTool(.claude):
            "Choose the signed native Claude Code executable installed on this Mac."
        case .signInRequired(.codex):
            "Sign in to Codex with ChatGPT using codex login in Terminal, then retry. Use the default private login file."
        case .signInRequired(.claude):
            "Sign in to Claude Code using claude auth login in Terminal, then retry."
        case .projectsUnsupported(let provider, _):
            "Update the local server to use \(provider.loginTitle) for Project Coding. No other account will be used."
        case .inspectionFailed(let provider):
            "Couldn’t verify \(provider.title). Check the installed CLI and your sign-in, then retry."
        case .invalidProject:
            "Choose an accessible project folder outside protected directories."
        case .trustRequired:
            "The saved project or server has changed. Choose and trust the folder again."
        case .accountChanged:
            "The local account has changed. Check your sign-in and confirm the provider again."
        case .keyAccountUnavailable:
            "Choose an existing Codex API account configured for this server."
        case .settingsUnavailable:
            "Couldn’t open the local setup settings. Check the app’s access to Application Support."
        }
    }
}

extension LocalSelection: CustomStringConvertible, CustomDebugStringConvertible {
    package var description: String { "LocalSelection(\(provider.rawValue), <private>)" }
    package var debugDescription: String { description }
}
