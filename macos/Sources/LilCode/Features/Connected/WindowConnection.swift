import Foundation

/// The view's UUIDs live only in this window. Outgoing intents always carry
/// the corresponding opaque server identity, never a view-generated ID.
@MainActor final class WindowConnection {
    var state: ConnectedState {
        didSet {
            if oldValue.accountID != state.accountID || oldValue.projectID != state.projectID
                || oldValue.projectBinding != state.projectBinding
            {
                threadIDs.removeAll()
                itemIDs.removeAll()
            }
        }
    }
    var send: (WindowIntent) -> Void = { _ in }
    private var threadIDs: [String: UUID] = [:]
    private var itemIDs: [ItemKey: UUID] = [:]
    private struct ItemKey: Hashable {
        let thread: String
        let id: String
    }

    init(_ state: ConnectedState) { self.state = state }

    func projectWindow() -> (account: Account, fresh: Draft, threads: [Conversation], selected: UUID?) {
        let models = Set(state.threads.map(\.model)).union(["Default"])
        let account = Account(
            id: state.accountID, name: state.accountName, provider: state.provider, models: models.sorted(),
            connected: state.hasAccount ? [.mac] : [])
        var ids: [String: UUID] = [:]
        var items: [ItemKey: UUID] = [:]
        let previousItems = itemIDs
        let threads = state.threads.map { row in
            let thread = threadIDs[row.id] ?? UUID()
            ids[row.id] = thread
            func item(_ id: String) -> UUID {
                let key = ItemKey(thread: row.id, id: id)
                let uuid = previousItems[key] ?? UUID()
                items[key] = uuid
                return uuid
            }
            let phase: Phase
            switch row.status {
            case .idle: phase = .idle
            case .working: phase = .streaming
            case .approval(let id, let summary, let folder, let details):
                phase = .waiting(
                    Approval(
                        id: item("approval/" + id), action: summary, folder: folder, serverID: id, details: details
                    ))
            }
            let entries = row.messages.map { message -> Entry in
                switch message {
                case .prompt(let id, let text): Entry(.prompt(text), id: item("item/" + id))
                case .reply(let id, let text): Entry(.reply(text), id: item("item/" + id))
                case .tool(let id, let text):
                    Entry(.activity(summary: "Tool result", detail: text), id: item("item/" + id))
                case .notice(let id, let text): Entry(.status(text), id: item("status/" + id))
                }
            }
            return Conversation(
                id: thread, project: state.project, title: row.title, age: row.age, pinned: row.pinned,
                draft: draft(row.input, model: row.model, owner: row.owner), entries: entries, phase: phase,
                changes: row.files.map { FileChange(path: $0.path, patch: $0.patch, preexisting: $0.before) },
                reviewNotice: row.reviewNotice, needsReview: row.needsReview)
        }
        threadIDs = ids
        itemIDs = items
        return (
            account, draft(state.fresh, model: state.initialModel ?? "Default"), threads,
            state.selected.flatMap { ids[$0] }
        )
    }

    private func draft(_ input: ConnectedState.Input, model: String, owner: ConnectedState.Account? = nil) -> Draft
    {
        Draft(
            text: input.text, location: input.worktree ? .worktree : .local, branch: input.base,
            access: state.projectID == nil ? .none : input.access,
            identity: Identity(
                accountID: owner?.id ?? state.accountID, provider: owner?.provider ?? state.provider, host: .mac,
                model: model))
    }

    func edit(_ value: Draft) {
        guard !state.locked || state.connecting else { return }
        let input = ConnectedState.Input(
            text: value.text, worktree: value.location == .worktree, base: value.branch, access: value.access
        )
        send(.edit(state.selected, input))
    }

    func serverID(for thread: UUID) -> String? {
        threadIDs.first { $0.value == thread }?.key
    }
}
