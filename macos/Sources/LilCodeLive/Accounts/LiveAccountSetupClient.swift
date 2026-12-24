import AppKit
import LilCodeClient

extension LiveApplication {
    func accountSetupClient() -> AccountSetupClient {
        AccountSetupClient(
            detect: { [detectProviders] provider in
                guard !Task.isCancelled else { return nil }
                return detectProviders()[provider]
            },
            signIn: { [weak self] choice in
                guard let self else { return .cancelled() }
                return await signInForSettings(LocalSelection(choice))
            },
            openGuide: { NSWorkspace.shared.open($0) },
            loadAccounts: { [weak self] in self?.loadAccounts($0) },
            addAccount: { [weak self] in self?.addAccount($0) },
            connect: { [weak self] in self?.connect(LocalSelection($0)) })
    }

    private func signInForSettings(_ selection: LocalSelection) async -> AccountSetupClient.SignIn {
        guard selection.isValid, selection.isSubscription, panel != nil, opening == nil,
            !quitting, !safety.frozen, !Task.isCancelled
        else { return .cancelled() }
        do {
            try await signIn(selection)
            try Task.checkCancellation()
            guard !quitting, !safety.frozen else { return .cancelled() }
            return .signedIn
        } catch {
            if Task.isCancelled || error is CancellationError {
                return .cancelled(draftPreserved: surface(setupWindowID)?.input.isEmpty == false)
            }
            if case LocalSetupError.missingTool = error { return .missingTool(Self.reason(for: error)) }
            return .failed
        }
    }
}
