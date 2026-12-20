import Foundation

package enum LocalProvider: String, CaseIterable, Codable, Sendable {
    case codex, claude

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

/// A connection describes billing and tool choice. Folder trust and the
/// access selected in each composer live outside the account record.
package struct LocalSelection: Codable, Equatable, Sendable {
    package let provider: LocalProvider
    package let executable: URL
    package let keyAccountID: String?
    private var otherExecutable: URL?
    private enum Auth: String, Codable { case subscription, apiKey }
    private let auth: Auth

    package var isSubscription: Bool { auth == .subscription }

    // Losing an API account ID must never restore a subscription instead.
    var isValid: Bool {
        switch auth {
        case .subscription: keyAccountID == nil
        case .apiKey: provider == .codex && keyAccountID?.isEmpty == false
        }
    }

    package init(
        provider: LocalProvider, executable: URL, detected: [LocalProvider: URL] = [:],
        keyAccountID: String? = nil
    ) {
        self.provider = provider
        self.executable = executable
        self.keyAccountID = keyAccountID
        auth = keyAccountID == nil ? .subscription : .apiKey
        otherExecutable = detected[provider == .codex ? .claude : .codex]
    }

    /// A second CLI may have been added after this account was saved.
    /// Share the confirmed launch options without changing this account's tool.
    func sharingTools(with launch: ServiceLaunch) -> Self {
        guard (provider == .codex ? launch.codex : launch.claude) == executable else { return self }
        var updated = self
        updated.otherExecutable = provider == .codex ? launch.claude : launch.codex
        return updated
    }

    package var launch: ServiceLaunch {
        ServiceLaunch(
            codex: provider == .codex ? executable : otherExecutable,
            claude: provider == .claude ? executable : otherExecutable,
            providerNetwork: true
        )
    }
}

package struct LocalAccount: Identifiable, Codable, Equatable, Sendable {
    package let id: String
    package let name: String
    package let selection: LocalSelection
}

package struct LocalProject: Identifiable, Codable, Equatable, Sendable {
    package let id: String
    package let url: URL
}

package struct LocalWorkspace: Sendable {
    package let selection: LocalSelection
    let project: LocalSettings.Project?
    package var projectID: String? { project?.value.id }
    package var projectURL: URL? { project?.value.url }
    package let accountID: String
    package let accountName: String
    package let session: ServiceSession
}

package enum LocalSetupError: Error, Equatable, LocalizedError {
    case missingTool(LocalProvider)
    case signInRequired(LocalProvider)
    case inspectionFailed(LocalProvider)
    case conversationAccessUnsupported(ServiceEndpoint)
    case invalidProject, trustRequired, accountChanged, keyAccountUnavailable, settingsUnavailable

    package var errorDescription: String? {
        switch self {
        case .missingTool(.codex):
            "Choose a trusted native Codex executable installed on this Mac."
        case .missingTool(.claude):
            "Choose the signed native Claude Code executable installed on this Mac."
        case .signInRequired(.codex):
            "Run codex login in Terminal, sign in with ChatGPT, then retry."
        case .signInRequired(.claude):
            "Run claude auth login in Terminal, then retry."
        case .conversationAccessUnsupported:
            "Update the local server to choose access for each conversation."
        case .inspectionFailed(let provider):
            "Couldn’t verify \(provider.title). Check the installed CLI and your sign-in, then retry."
        case .invalidProject:
            "Choose an accessible project folder outside protected directories."
        case .trustRequired:
            "The saved project changed. Choose and trust the folder again."
        case .accountChanged:
            "The saved account changed. Check your sign-in and reconnect the account."
        case .keyAccountUnavailable:
            "Choose a configured Codex API account or add a new key."
        case .settingsUnavailable:
            "Couldn’t open saved accounts and projects. Check access to Application Support."
        }
    }
}

extension LocalSelection: CustomStringConvertible, CustomDebugStringConvertible {
    package var description: String { "LocalSelection(\(provider.rawValue), <private>)" }
    package var debugDescription: String { description }
}

extension LocalAccount: CustomStringConvertible, CustomDebugStringConvertible {
    package var description: String { "LocalAccount(<private>)" }
    package var debugDescription: String { description }
}

extension LocalProject: CustomStringConvertible, CustomDebugStringConvertible {
    package var description: String { "LocalProject(<private>)" }
    package var debugDescription: String { description }
}

extension LocalWorkspace: CustomStringConvertible, CustomDebugStringConvertible {
    package var description: String { "LocalWorkspace(<private>)" }
    package var debugDescription: String { description }
}
