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

    func perform(_ command: Command, model: ConversationModel) {
        guard !state.locked else { return }
        switch command {
        case .chooseProject(let id) where id == nil || state.projects.contains(where: { $0.id == id }):
            if id == state.projectID { send(.select(nil)) } else { send(.chooseProject(id)) }
        case .addProject:
            send(.addProject)
        case .account(let id) where id != state.accountID && state.accounts.contains(where: { $0.id == id }):
            send(.chooseAccount(id))
        case .addAccount:
            send(.addAccount)
        case .new(let project) where project == state.project:
            send(.select(nil))
        case .select(let id):
            guard let row = state.threads.first(where: { threadIDs[$0.id] == id }) else { return }
            send(.select(row.id))
        case .access(let value) where state.canChooseAccess:
            var input = model.draft
            input.access = value
            if value == .none && state.selected == nil {
                input.location = .local
                input.branch = "HEAD"
            }
            model.draft = input
            model.changed()
        case .branch(let base)
        where state.canChooseAccess && model.draft.access != .none && state.selected == nil
            && state.branches.contains(base):
            model.draft.branch = base
            model.changed()
        case .location(let location)
        where state.canChooseAccess && model.draft.access != .none && state.selected == nil:
            model.draft.location = location
            model.changed()
        case .send:
            guard state.canSend, !model.draft.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                (model.current?.phase ?? .idle).canSend
            else { return }
            send(.send(state.selected))
        case .stop:
            if state.canStop, let selected = state.selected { send(.stop(selected)) }
        case .respond(let id, let approval, let allow):
            guard state.canDecide, let thread = state.selected, threadIDs[thread] == id,
                model.current?.phase == .waiting(approval), let request = approval.serverID,
                let details = approval.details
            else { return }
            send(.decide(thread: thread, approval: request, details: details, allow: allow))
        default:
            // Organization and provider binding are not simulated for live threads.
            break
        }
    }
}
