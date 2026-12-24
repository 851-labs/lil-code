import Foundation

@MainActor
package final class AccountSetupModel {
    package private(set) var state: AccountSetupState
    package var changed: () -> Void = {}
    package var dismiss: () -> Void = {}
    private let client: AccountSetupClient
    private(set) var operation: Task<Void, Never>?
    private var generation = 0
    private var closed = false

    package init(
        detected: [LocalProvider: URL], selection: AccountChoice? = nil, client: AccountSetupClient
    ) {
        state = AccountSetupState(detected: detected, selection: selection)
        self.client = client
    }

    package func send(_ action: AccountSetupState.Action) {
        guard !closed else { return }
        if case .back = action, state.progress == nil && !state.needsSignIn {
            dismiss()
            return
        }
        let effect = state.apply(action)
        if operation != nil && !state.signingIn && !state.checkingTool {
            invalidate()
        }
        switch effect {
        case .detect(let provider):
            let ticket = generation
            operation = Task { [weak self, detect = client.detect] in
                guard !Task.isCancelled else { return }
                let url = await detect(provider)
                guard let self, generation == ticket, !Task.isCancelled else { return }
                operation = nil
                send(.found(provider, url))
            }
        case .signIn(let choice):
            let ticket = generation
            operation = Task { [weak self, signIn = client.signIn] in
                let result: AccountSetupClient.SignIn = Task.isCancelled ? .cancelled() : await signIn(choice)
                guard let self, generation == ticket else { return }
                operation = nil
                finishSignIn(result, choice: choice)
            }
        case .cancelSignIn:
            // Wait for the tool to exit before offering a second login.
            operation?.cancel()
        case .installGuide(let provider):
            guard let url = URL(string: provider.installationGuide), client.openGuide(url) else {
                send(.error("Couldn’t open the installation guide. Check your default browser and try again."))
                return
            }
        case .loadAccounts(let request): client.loadAccounts(request)
        case .addAccount(let request): client.addAccount(request)
        case .connect(let choice): client.connect(choice)
        case nil: break
        }
        // A host can cancel or switch providers from the first progress update.
        // Give it a task to cancel before publishing that state.
        if !closed { changed() }
    }

    private func finishSignIn(_ result: AccountSetupClient.SignIn, choice: AccountChoice) {
        guard state.signingIn, state.provider == choice.provider else { return }
        let provider = choice.provider
        switch result {
        case .cancelled(let preserved):
            let message = preserved ? "Sign-in canceled. Your draft is still here." : "Sign-in canceled."
            send(.error(message, signIn: provider))
        case _ where Task.isCancelled || !state.canCancelSignIn:
            send(.error("Sign-in canceled.", signIn: provider))
        case .signedIn:
            // Login never grants access by itself. Recheck the same selection.
            send(.finishedSignIn(choice))
        case .missingTool(let message):
            send(.error(message, missingTool: provider))
        case .failed:
            send(.error("Couldn’t finish sign-in. Try again or use the command in Terminal.", signIn: provider))
        }
    }

    private func invalidate() {
        generation += 1
        operation?.cancel()
        operation = nil
    }

    package func close() {
        guard !closed else { return }
        closed = true
        invalidate()
    }

    deinit { operation?.cancel() }
}

extension LocalProvider {
    fileprivate var installationGuide: String {
        switch self {
        case .codex: "https://learn.chatgpt.com/docs/codex/cli"
        case .claude: "https://code.claude.com/docs/en/quickstart"
        case .opencode: "https://opencode.ai/docs/"
        }
    }
}
