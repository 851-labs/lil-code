import Foundation

/// Only the existing distribution bundle owns production data. Unbundled
/// tools also use the development identity, regardless of their filename.
package enum AppEdition: String, Sendable {
    case production = "com.dylanplayer.lil-code"
    case development = "com.dylanplayer.lil-code.dev"

    package static let current = AppEdition(bundleIdentifier: Bundle.main.bundleIdentifier)

    package init(bundleIdentifier: String?) {
        self = bundleIdentifier == Self.production.rawValue ? .production : .development
    }

    package var name: String { self == .production ? "Lil Code" : "Lil Code Dev" }

    /// Keep Sparkle out of the Dev launch path, even with a copied appcast.
    @MainActor package func updater(_ make: () -> any UpdateCommands) -> (any UpdateCommands)? {
        self == .production ? make() : nil
    }
}
