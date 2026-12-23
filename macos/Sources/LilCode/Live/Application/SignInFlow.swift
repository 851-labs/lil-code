import Foundation

extension LiveApplication {
    /// The repair button is the only entry into a provider's interactive
    /// login. A successful exit is not evidence that this account is ready.
    func beginSignIn(_ selection: LocalSelection) {
        guard selection.isValid, selection.isSubscription, let panel, opening == nil,
            !quitting, !safety.frozen
        else { return }
        let id = UUID()
        openingID = id
        opening = Task { [weak self, weak panel, signIn] in
            do {
                try await signIn(selection)
                try Task.checkCancellation()
                guard let self, let panel, openingID == id, !quitting else { return }
                opening = nil
                panel.finishedSignIn()
                connect(selection)
            } catch {
                guard let self, let panel, openingID == id, !quitting else { return }
                opening = nil
                let message: String
                if Task.isCancelled || error is CancellationError {
                    message =
                        surface(setupWindowID)?.input.isEmpty == false
                        ? "Sign-in canceled. Your draft is still here." : "Sign-in canceled."
                } else if case LocalSetupError.missingTool = error {
                    panel.showError(Self.reason(for: error), missingTool: selection.provider)
                    return
                } else {
                    message = "Couldn’t finish sign-in. Try again or use the command in Terminal."
                }
                panel.showError(message, signIn: selection.provider)
            }
        }
    }
}
