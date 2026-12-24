import Foundation

/// The same identity owns editor history, navigation and open draft menus.
struct DraftKey: Hashable {
    let project: String
    let thread: UUID?
    let scope: UpdateScope?
    let connected: ConnectedState.EditorScope?

    /// Only an explicit handoff of the same unsent draft can carry undo
    /// across an account or folder change. Replacing a grant starts fresh.
    func continuesDraft(from previous: Self) -> Bool {
        previous.thread == nil && thread == nil
            && (previous.connected?.accountID != connected?.accountID
                || previous.connected?.projectID != connected?.projectID)
    }
}

extension ConversationModel {
    var draftKey: DraftKey {
        DraftKey(
            project: project, thread: selected, scope: updates?.scope, connected: connection?.state.editorScope)
    }
}
