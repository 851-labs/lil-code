import Foundation
import LilCodeClient

/// Keep each installation's device identity, settings, credentials and drafts together.
struct LocalInstallation: Sendable {
    static let current = Self(
        .current, support: .applicationSupportDirectory, bundleID: Bundle.main.bundleIdentifier)

    let root: URL
    let keychainService: String
    let preferencesDomain: String?
    private let previousRoot: URL?

    init(_ edition: AppEdition, support: URL, bundleID: String? = nil) {
        // The helper in 0.1.0 cannot share its database with this generation.
        // Keep these identifiers stable across compatible updates.
        if edition == .production {
            let domain = edition.rawValue + ".profile-2"
            root = support.appending(path: "Lil Code Profile 2", directoryHint: .isDirectory)
            keychainService = domain + ".local-service"
            preferencesDomain = domain
            previousRoot = support.appending(path: "Lil Code", directoryHint: .isDirectory)
            return
        }
        previousRoot = nil
        preferencesDomain = nil
        // An isolated preview gets its own preferences domain, service,
        // Keychain namespace and draft store, even after a Finder relaunch.
        // No environment switch can redirect a production installation.
        let prefix = AppEdition.development.rawValue + ".preview."
        if let bundleID, bundleID.hasPrefix(prefix),
            let id = UUID(uuidString: String(bundleID.dropFirst(prefix.count)))
        {
            let suffix = id.uuidString.lowercased()
            root = support.appending(path: "Lil Code Preview " + suffix, directoryHint: .isDirectory)
            keychainService = prefix + suffix + ".local-service"
        } else {
            root = support.appending(path: edition.name, directoryHint: .isDirectory)
            keychainService = edition.rawValue + ".local-service"
        }
    }

    var preferences: UserDefaults? {
        guard let preferencesDomain else { return .standard }
        return UserDefaults(suiteName: preferencesDomain)
    }

    // Check only for the presence of 0.1.0 data. Never open it with the new helper.
    var hasPreviousProfile: Bool {
        guard let previousRoot else { return false }
        return ["Workspace.json", "Local Service/state.sqlite", "Drafts"].contains {
            FileManager.default.fileExists(atPath: previousRoot.appending(path: $0).path)
        }
    }

    var settings: URL { root.appending(path: "Accounts.json") }
    var drafts: URL { root.appending(path: "Drafts", directoryHint: .isDirectory) }
    var profile: URL { root.appending(path: "Local Service", directoryHint: .isDirectory) }
}
