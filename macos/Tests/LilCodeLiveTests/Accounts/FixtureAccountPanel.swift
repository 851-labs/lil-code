import Foundation
import LilCodeClient
import Testing

/// Isolate native sheet and credential failure tests from the service.
@MainActor
func fixtureAccountPanel(
    detected: [LocalProvider: URL],
    loadAccounts: @escaping (AccountSetupClient.Request) -> Void = { _ in Issue.record("Unexpected account load")
    },
    addAccount: @escaping (AccountSetupClient.Request) -> Void = { _ in Issue.record("Unexpected key sheet") },
    connect: @escaping (AccountChoice) -> Void = { _ in Issue.record("Unexpected connection") },
    onCancel: @escaping @MainActor () -> Void = {}
) -> AccountSetupPanel {
    let client = AccountSetupClient(
        detect: { _ in
            Issue.record("Unexpected detection")
            return nil
        },
        signIn: { _ in
            Issue.record("Unexpected login")
            return .failed
        },
        openGuide: { _ in
            Issue.record("Unexpected browser navigation")
            return false
        }, loadAccounts: loadAccounts, addAccount: addAccount, connect: connect)
    return AccountSetupPanel(
        model: AccountSetupModel(detected: detected, client: client), onCancel: onCancel)
}
