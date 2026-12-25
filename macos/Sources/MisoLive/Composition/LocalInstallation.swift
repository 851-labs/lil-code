import Foundation
import MisoClient

/// Keep each installation's device identity, settings, credentials and drafts together.
struct LocalInstallation: Sendable {
    static let current = Self(
        .current, support: .applicationSupportDirectory, bundleID: Bundle.main.bundleIdentifier)

    let root: URL
    let keychainService: String
    private let previousRoots: [URL]

    init(_ edition: AppEdition, support: URL, bundleID: String? = nil) {
        // Keep these identifiers stable across compatible updates.
        if edition == .production {
            root = support.appending(path: edition.name, directoryHint: .isDirectory)
            keychainService = edition.rawValue + ".local-service"
            previousRoots = ["Lil Code", "Lil Code Profile 2"].map {
                support.appending(path: $0, directoryHint: .isDirectory)
            }
            return
        }
        previousRoots = []
        // An isolated preview gets its own preferences domain, service,
        // Keychain namespace and draft store, even after a Finder relaunch.
        // No environment switch can redirect a production installation.
        let prefix = AppEdition.development.rawValue + ".preview."
        if let bundleID, bundleID.hasPrefix(prefix),
            let id = UUID(uuidString: String(bundleID.dropFirst(prefix.count)))
        {
            let suffix = id.uuidString.lowercased()
            root = support.appending(path: "Miso Preview " + suffix, directoryHint: .isDirectory)
            keychainService = prefix + suffix + ".local-service"
        } else {
            root = support.appending(path: edition.name, directoryHint: .isDirectory)
            keychainService = edition.rawValue + ".local-service"
        }
    }

    // Check only for the presence of data from Lil Code. Never open it with the new helper.
    var hasPreviousProfile: Bool {
        previousRoots.contains { root in
            ["Workspace.json", "Accounts.json", "Local Service/state.sqlite", "Drafts"].contains {
                FileManager.default.fileExists(atPath: root.appending(path: $0).path)
            }
        }
    }

    var settings: URL { root.appending(path: "Accounts.json") }
    var drafts: URL { root.appending(path: "Drafts", directoryHint: .isDirectory) }
    var profile: URL { root.appending(path: "Local Service", directoryHint: .isDirectory) }
}
