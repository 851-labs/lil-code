import Foundation
import LilCodeClient

package struct ServiceLaunch: Codable, Equatable, Sendable {
    package let codex: URL?
    package let claude: URL?
    package let opencode: URL?
    package let providerNetwork: Bool

    package init(codex: URL? = nil, claude: URL? = nil, opencode: URL? = nil, providerNetwork: Bool = false) {
        self.codex = codex
        self.claude = claude
        self.opencode = opencode
        self.providerNetwork = providerNetwork
    }

    init(tools: [LocalProvider: URL]) {
        self.init(codex: tools[.codex], claude: tools[.claude], opencode: tools[.opencode], providerNetwork: true)
    }

    subscript(_ provider: LocalProvider) -> URL? {
        switch provider {
        case .codex: codex
        case .claude: claude
        case .opencode: opencode
        }
    }

    var tools: [LocalProvider: URL] {
        Dictionary(
            uniqueKeysWithValues: LocalProvider.allCases.compactMap { item in
                self[item].map { (item, $0) }
            })
    }

    func arguments() throws -> [String] {
        var flags = [String]()
        for provider in LocalProvider.allCases {
            guard let url = self[provider] else { continue }
            guard url.isFileURL, url.path.hasPrefix("/"), !url.path.utf8.contains(0) else {
                throw ServiceFailure.invalidRequest
            }
            flags += ["--" + provider.rawValue, url.path]
        }
        if providerNetwork { flags.append("--provider-network") }
        return flags
    }
}

/// A discovery report never confers control authority. Only a successful
/// authenticated ensure permits management of the matching instance.
package enum ServiceStatus: Equatable, Sendable {
    case vacant, stale, starting, occupied
    case ready(ServiceEndpoint)
    case external(ServiceEndpoint)
}

package struct ServiceEndpoint: Equatable, Sendable {
    package let url: URL
    package let deviceID: String
    package let instanceID: String?
    package let version: Int
    package let started: Bool

    func sameInstance(as other: Self) -> Bool {
        instanceID != nil && instanceID == other.instanceID && deviceID == other.deviceID
            && url == other.url && version == other.version
    }

    package init(url: URL, deviceID: String, instanceID: String?, version: Int, started: Bool) {
        self.url = url
        self.deviceID = deviceID
        self.instanceID = instanceID
        self.version = version
        self.started = started
    }
}

/// An external bearer has no known client ID until the SDK checks client.current.
package struct ServiceSession: Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    package let endpoint: ServiceEndpoint
    package let token: String
    package let clientID: String?

    package init(endpoint: ServiceEndpoint, token: String, clientID: String?) {
        self.endpoint = endpoint
        self.token = token
        self.clientID = clientID
    }

    package var description: String { "ServiceSession(<private>)" }
    package var debugDescription: String { description }
}

/// Never pass a raw subprocess diagnostic or a private JSON decoding error to the UI.
package enum ServiceFailure: Error, Equatable, LocalizedError {
    case missingHelper, credentials, unavailable, occupied, denied, changed, busy
    case incompatible, configurationMismatch, invalidRequest, invalidResponse

    package var errorDescription: String? {
        switch self {
        case .missingHelper: "This copy of Lil Code is missing its local helper."
        case .credentials: "Lil Code couldn’t access the saved credentials for this profile."
        case .unavailable: "The local server did not confirm the operation. Check its status before retrying."
        case .occupied: "Another server is using this profile. Connect to it with an external session."
        case .denied: "The local server denied access."
        case .changed: "The server identity or instance changed. Reconnect before continuing."
        case .busy: "Let active work finish before stopping the local server."
        case .incompatible: "This server does not support the required version of the Lil Code API."
        case .configurationMismatch: "The running server has different provider settings. Stop it when idle first."
        case .invalidRequest: "Check the local server settings and try again."
        case .invalidResponse: "The helper returned an unreadable response. Check the server before retrying."
        }
    }
}
