import Foundation
import LilCodeClient

/// Keep the original production paths and Keychain service stable. The
/// helper stores its device identity and endpoint under its own profile.
struct LocalInstallation: Sendable {
    static let current = Self(
        .current, support: .applicationSupportDirectory, bundleID: Bundle.main.bundleIdentifier)

    let root: URL
    let keychainService: String
    let isPreview: Bool

    init(_ edition: AppEdition, support: URL, bundleID: String? = nil) {
        // An isolated preview gets its own preferences domain, service,
        // Keychain namespace and draft store, even after a Finder relaunch.
        // No environment switch can redirect a production installation.
        let prefix = AppEdition.development.rawValue + ".preview."
        if edition == .development, let bundleID, bundleID.hasPrefix(prefix),
            let id = UUID(uuidString: String(bundleID.dropFirst(prefix.count)))
        {
            isPreview = true
            let suffix = id.uuidString.lowercased()
            root = support.appending(path: "Lil Code Preview " + suffix, directoryHint: .isDirectory)
            keychainService = prefix + suffix + ".local-service"
        } else {
            isPreview = false
            root = support.appending(path: edition.name, directoryHint: .isDirectory)
            keychainService = edition.rawValue + ".local-service"
        }
    }

    var settings: URL { root.appending(path: "Accounts.json") }
    var drafts: URL { root.appending(path: "Drafts", directoryHint: .isDirectory) }
    var profile: URL { root.appending(path: "Local Service", directoryHint: .isDirectory) }
}
