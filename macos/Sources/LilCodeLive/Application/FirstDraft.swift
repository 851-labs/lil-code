import AppKit
import LilCodeClient

/// An in-memory draft before a device and account are verified. It has no
/// service, grant, project, submission handler or persistent storage key.
@MainActor final class FirstDraft {
    let selection: LocalSelection
    let surface: ConnectedWindow
    private(set) var suspended = false

    init(selection: LocalSelection, defaults: UserDefaults?, updates: (any UpdateCommands)?) {
        self.selection = selection
        let provider = selection.provider.title
        var state = ConnectedState(
            project: "No project", provider: provider, accountID: UUID().uuidString,
            accountName: provider, subscription: selection.isSubscription)
        state.locked = true
        state.connecting = true
        surface = ConnectedWindow(state: state, defaults: defaults, updates: updates)
    }

    func matches(_ other: LocalSelection) -> Bool {
        selection.provider == other.provider && selection.keyAccountID == other.keyAccountID
            && selection.isSubscription == other.isSubscription
    }

    func present(visible: Bool) {
        suspended = false
        if visible {
            surface.show()
            surface.welcome()
        } else {
            surface.focus()
        }
    }

    func suspend() {
        suspended = true
        surface.window.orderOut(nil)
    }
}

extension LiveApplication {
    /// Returning users can start typing too. If a saved editor contains a
    /// different draft, mount it in its own window after verification.
    func startFirstDraft(for choice: LocalSelection, restoring: Bool) -> Bool {
        guard windows.isEmpty, let panel else { return true }
        if let firstDraft, !firstDraft.matches(choice) {
            guard mayDiscardFirstDraft() else {
                panel.showError("Choose the original account to continue your draft.")
                return false
            }
            discardFirstDraft()
        }
        let draft =
            firstDraft
            ?? FirstDraft(selection: choice, defaults: presentWindows ? .standard : nil, updates: updates)
        firstDraft = draft
        draft.surface.requestClose = { [weak self] in
            guard let self, mayDiscardFirstDraft() else { return false }
            dismissSetup()
            return false
        }
        draft.present(visible: presentWindows)
        if presentWindows, !restoring { panel.depart(over: draft.surface.window) }
        return true
    }

    func mayDiscardFirstDraft() -> Bool {
        guard let firstDraft, !firstDraft.surface.input.isEmpty || firstDraft.surface.composing else {
            return true
        }
        guard presentWindows else { return false }
        let alert = NSAlert()
        alert.messageText = "Discard your draft?"
        alert.informativeText = "Your account isn’t connected yet. This message is only in this window."
        alert.addButton(withTitle: "Keep Draft")
        alert.addButton(withTitle: "Discard").hasDestructiveAction = true
        return alert.runModal() == .alertSecondButtonReturn
    }

    func discardFirstDraft() {
        firstDraft?.surface.window.close()
        firstDraft = nil
    }
}
