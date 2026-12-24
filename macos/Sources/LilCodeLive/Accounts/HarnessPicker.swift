import Foundation
import LilCodeClient

extension LiveApplication {
    func chooseHarness(_ rawValue: String, in id: UUID) {
        guard let tool = catalog.harnesses.first(where: { $0.id == rawValue }),
            let provider = LocalProvider(rawValue: rawValue), signingIn[id] == nil,
            !quitting, !safety.frozen, surface(id) != nil
        else { return }
        guard tool.setup == .subscription, provider.supportsSubscription,
            let launch = service?.launch, let url = launch[provider]
        else {
            showAccounts(in: id, provider: provider)
            return
        }
        connectSubscription(.init(provider: provider, executable: url, detected: launch.tools), in: id)
    }

    func repairAccount(_ account: ConnectedState.Account, in id: UUID) {
        guard let tool = catalog.harnesses.first(where: { $0.name == account.provider }) else { return }
        if account.subscription {
            chooseHarness(tool.id, in: id)
        } else {
            showAccounts(in: id, provider: LocalProvider(rawValue: tool.id), apiBilling: true)
        }
    }

    private func connectSubscription(_ selection: LocalSelection, in id: UUID) {
        guard selection.isSubscription, selection.isValid, !quitting, !safety.frozen else { return }
        repairs[id] = nil
        if let window = windows[id] {
            navigate(.connect(selection), in: window)
        } else if draftWindows[id] != nil {
            connect(selection, in: id)
        }
    }

    func connectSaved(_ account: String, in draft: FirstDraft, thread: String? = nil) {
        guard opening == nil, panel?.isSigningIn != true, signingIn[draft.id] == nil else { return }
        let attempt = UUID()
        openingID = attempt
        opening = Task { [weak self, setup, weak draft] in
            let selected = try? await setup.selection(for: account)
            guard let self, !Task.isCancelled, openingID == attempt, !quitting else { return }
            opening = nil
            guard let draft, draftWindows[draft.id] === draft else { return }
            guard let selected else {
                showAccounts(in: draft.id)
                return
            }
            connect(selected, restoring: true, in: draft.id, account: account, thread: thread)
        }
    }

    func accountFailed(_ error: Error, selection: LocalSelection, in id: UUID) {
        if case LocalSetupError.signInRequired(let provider) = error, selection.provider == provider,
            selection.isSubscription
        {
            repairs[id] = selection
            accountNotice(WindowNotice("Sign In to \(provider.loginTitle)", .signIn), in: id)
        } else {
            repairs[id] = nil
            let message =
                selection.isSubscription
                ? "Reconnect \(selection.provider.title) in Accounts"
                : "Review API billing in Accounts"
            accountNotice(WindowNotice(message, .setup), in: id)
        }
    }

    private func accountNotice(_ message: WindowNotice, in id: UUID) {
        if let draft = draftWindows[id] {
            draft.notice = message
            draft.render(catalog)
        } else {
            windows[id]?.showAccountNotice(message)
        }
        surface(id)?.focus()
    }

    /// Never launch a provider login during discovery, activation or restoration.
    /// Only this user-invoked action and the equivalent Settings action may do so.
    func recoverAccount(in id: UUID) {
        if let task = signingIn[id] {
            task.cancel()
            return
        }
        guard !quitting, !safety.frozen, let choice = repairs[id], surface(id) != nil else { return }
        accountNotice(WindowNotice("Cancel Sign-In", .cancelSignIn), in: id)
        signingIn[id] = Task { [weak self, signIn] in
            do {
                try await signIn(choice)
                try Task.checkCancellation()
                guard let self, !quitting else { return }
                signingIn[id] = nil
                guard repairs[id] == choice else { return }
                connectSubscription(choice, in: id)
            } catch {
                guard let self, !quitting else { return }
                signingIn[id] = nil
                guard repairs[id] == choice else { return }
                if Task.isCancelled || error is CancellationError {
                    accountNotice(WindowNotice("Sign-in canceled · Sign In", .signIn), in: id)
                } else {
                    accountNotice(WindowNotice("Sign-in failed · Open Accounts", .setup), in: id)
                }
            }
        }
    }
}
