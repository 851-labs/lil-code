import Sparkle

/// Sparkle can finish a staged installation on ordinary quit, even if no relaunch was requested.
/// Keep the quit interlock armed until cancellation completes or the user approves a safe restart.
@MainActor final class InstallationGate {
    typealias Reply = (SPUUserUpdateChoice) -> Void

    private enum Phase { case idle, staging, ready, preparing, approved, cancelling, deferred }
    private var phase = Phase.idle
    private var pending: Reply?
    private var dismissedResume = false
    private(set) var preparation: Task<Void, Never>?
    private let prepare: @MainActor () async -> String?
    private let blocker: @MainActor () -> String?
    private let ended: @MainActor () -> Void
    private let explain: (String) -> Void
    private let retry = "Choose Check for Updates… to try again."

    init(
        prepare: @escaping @MainActor () async -> String?,
        blocker: @escaping @MainActor () -> String?,
        explain: @escaping (String) -> Void,
        ended: @escaping @MainActor () -> Void = {}
    ) {
        self.prepare = prepare
        self.blocker = blocker
        self.explain = explain
        self.ended = ended
    }

    /// A fresh feed fetch (as opposed to resuming a staged installer) follows Sparkle's
    /// negative installer probe. Even if the fetch then fails, an old veto no longer applies.
    func freshCheck() {
        if phase == .deferred { phase = .idle }
    }

    func beginDownload() { phase = .staging }

    func ready(reply: @escaping Reply) {
        phase = .ready
        pending = reply
    }

    func choose(_ choice: SPUUserUpdateChoice, resuming: Bool = false) {
        guard phase == .ready, let reply = pending else { return }
        pending = nil
        guard choice == .install else {
            // Sparkle can label a resumed installer's dismiss button “Install on Quit”.
            dismissedResume = resuming && choice == .dismiss
            cancel(reply)
            return
        }
        requestInstall(cancel: reply) { reply(.install) }
    }

    // A denied quit can bring Sparkle's Install and Relaunch button back. Require fresh approval.
    func retryTermination(_ retry: @escaping () -> Void) {
        guard phase == .approved || phase == .deferred else { return }
        requestInstall(cancel: nil, install: retry)
    }

    private func requestInstall(cancel reply: Reply?, install: @escaping () -> Void) {
        phase = .preparing
        preparation = Task { @MainActor in
            guard !Task.isCancelled else { return }
            let reason = await prepare()
            guard !Task.isCancelled else { return }
            preparation = nil
            if let reason = reason ?? blocker() {
                ended()
                if let reply { cancel(reply) } else { phase = .deferred }
                explain("\(reason) \(retry)")
                return
            }
            phase = .approved
            install()
        }
    }

    private func cancel(_ reply: Reply) {
        phase = .cancelling
        // .dismiss would install on quit. At Ready, .skip cancels without skipping the build.
        // A resumed installer also records a skip, which a manual check clears.
        reply(.skip)
    }

    func canRelaunch() -> Bool {
        guard phase == .approved else { return false }
        if let reason = blocker() {
            // The installer can still be waiting for quit. Do not let a later ordinary quit bypass it.
            phase = .deferred
            ended()
            explain("\(reason) \(retry)")
            return false
        }
        return true
    }

    func canTerminate() -> Bool {
        switch phase {
        case .idle: return true
        case .approved: return canRelaunch()
        case .ready:
            choose(.skip)
            explain("The update was canceled. Quit again to close Lil Code, or choose Check for Updates… later.")
        case .staging: explain("Finish or cancel the update before quitting Lil Code.")
        case .preparing: explain("Wait for Lil Code to finish checking that restarting is safe.")
        case .cancelling: explain("Wait for Lil Code to finish canceling the update.")
        case .deferred: explain("A staged update is waiting for a safe restart. \(retry)")
        }
        return false
    }

    func finishCycle() {
        let interrupted = phase == .preparing || phase == .approved
        preparation?.cancel()
        preparation = nil
        pending = nil
        if phase != .deferred { phase = .idle }
        if interrupted { ended() }
        if dismissedResume {
            dismissedResume = false
            explain("No update is scheduled to install when you quit. \(retry)")
        }
    }
}
