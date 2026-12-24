import Foundation

package enum ComposerPrimary: Equatable {
    case send(enabled: Bool)
    case stop(enabled: Bool)
    case waitingForApproval
}

struct ComposerNotice: Equatable {
    enum Action: Equatable {
        case accounts
        case recover(ConnectedState.Recovery)
    }
    let title: String
    let action: Action?
    let inline: Bool
}

struct ComposerEditor {
    let key: DraftKey
    let freshIdentity: UUID?
    let text: String
    let prompt: String
    let editable: Bool
    let notice: ComposerNotice?
}

extension ConversationModel {
    var composerEditor: ComposerEditor {
        let state = connection?.state
        return ComposerEditor(
            key: draftKey, freshIdentity: state?.freshIdentity, text: draft.text,
            prompt: selected == nil ? "Ask anything…" : "Ask a follow-up…",
            editable: !browsing && (state?.acceptsDraftEdits ?? true), notice: composerNotice)
    }

    /// Typing only changes the primary action. It never needs to rebuild a menu.
    func primaryButton(for text: String) -> ComposerPrimary {
        switch current?.phase ?? .idle {
        case .streaming: .stop(enabled: canStop)
        case .waiting: .waitingForApproval
        case .idle, .failed: .send(enabled: canSend(text))
        }
    }

    var composerNotice: ComposerNotice? {
        if let state = connection?.state {
            guard let title = state.notice else { return nil }
            let recovery = state.locked ? nil : state.recovery
            return .init(title: title, action: recovery.map(ComposerNotice.Action.recover), inline: true)
        }
        if browsing { return .init(title: "Archived conversation", action: nil, inline: false) }
        if !available {
            let name = account?.name ?? "Choose Harness"
            return .init(
                title: "Connect \(name) on \(draft.identity.host.rawValue) in Accounts",
                action: .accounts, inline: false)
        }
        guard !permits(draft) else { return nil }
        return .init(title: "Choose project access to start a worktree", action: nil, inline: false)
    }

    /// An old click must not turn a retry into a new recovery action.
    func followComposerNotice(_ shown: ComposerNotice, openAccounts: () -> Void) {
        guard shown == composerNotice, let action = shown.action else { return }
        switch action {
        case .accounts: openAccounts()
        case .recover(.retry): perform(.retryPending)
        case .recover(let recovery): connection?.send(.recover(recovery))
        }
    }
}
