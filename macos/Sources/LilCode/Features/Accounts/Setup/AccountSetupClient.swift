import Foundation

/// Bound to the workspace that opened Settings. Detection and browser sign-in
/// end with this feature. Connecting and managing accounts involve the host's
/// windows, service and secure sheet, so the workspace coordinates them.
@MainActor
package struct AccountSetupClient {
    package enum SignIn: Sendable {
        case signedIn
        case cancelled(draftPreserved: Bool = false)
        case missingTool(String)
        case failed
    }

    package struct Request: Sendable {
        package let provider: LocalProvider
        package let tools: [LocalProvider: URL]
    }

    let detect: @Sendable (LocalProvider) async -> URL?
    let signIn: @MainActor (AccountChoice) async -> SignIn
    let openGuide: (URL) -> Bool
    let loadAccounts: (Request) -> Void
    let addAccount: (Request) -> Void
    let connect: (AccountChoice) -> Void

    package init(
        detect: @escaping @Sendable (LocalProvider) async -> URL?,
        signIn: @escaping @MainActor (AccountChoice) async -> SignIn,
        openGuide: @escaping (URL) -> Bool,
        loadAccounts: @escaping (Request) -> Void,
        addAccount: @escaping (Request) -> Void,
        connect: @escaping (AccountChoice) -> Void
    ) {
        self.detect = detect
        self.signIn = signIn
        self.openGuide = openGuide
        self.loadAccounts = loadAccounts
        self.addAccount = addAccount
        self.connect = connect
    }
}
