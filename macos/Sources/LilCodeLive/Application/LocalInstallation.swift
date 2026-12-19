import Foundation
import LilCodeClient

/// Keep the original production paths and Keychain service stable. The
/// helper stores its device identity and endpoint under its own profile.
struct LocalInstallation: Sendable {
    static let current = Self(.current, support: .applicationSupportDirectory)

    let root: URL
    let keychainService: String

    init(_ edition: AppEdition, support: URL) {
        root = support.appending(path: edition.name, directoryHint: .isDirectory)
        keychainService = edition.rawValue + ".local-service"
    }

    var settings: URL { root.appending(path: "Workspace.json") }
    var drafts: URL { root.appending(path: "Drafts", directoryHint: .isDirectory) }
    var profile: URL { root.appending(path: "Local Service", directoryHint: .isDirectory) }
}
