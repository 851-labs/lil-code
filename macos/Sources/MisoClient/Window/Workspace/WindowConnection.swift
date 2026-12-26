import Foundation

/// The view's UUIDs live only in this window. Outgoing intents always carry
/// the corresponding opaque server identity, never a view-generated ID.
@MainActor package final class WindowConnection {
    package internal(set) var state: ConnectedState {
        didSet {
            if oldValue.profile != state.profile
                || (state.profile == nil && oldValue.editorScope != state.editorScope)
            {
                threadIDs.removeAll()
                sectionIDs.removeAll()
                itemIDs.removeAll()
                recent.removeAll()
            }
        }
    }
    package var send: (WindowIntent) -> Void = { _ in }
    private var threadIDs: [String: UUID] = [:]
    private var sectionIDs: [String: UUID] = [:]
    // Keep recent entry IDs through a switch. Transcript anchors use these IDs.
    private var itemIDs: [String: [String: UUID]] = [:]
    private var recent: [String] = []

    package init(_ state: ConnectedState) { self.state = state }

    func replace(_ row: ConnectedState.Row) {
        var next = state
        next.threads.removeAll { $0.id == row.id }
        next.threads.insert(row, at: 0)
        state = next
    }

    func projectWindow() -> (
        account: Account, fresh: Draft, threads: [Conversation], sections: [ThreadSection], selected: UUID?
    ) {
        let models = Set(state.threads.map(\.model)).union(["Default"])
        let account = Account(
            id: state.accountID, name: state.accountName, provider: state.provider, models: models.sorted(),
            connected: state.hasAccount ? [.mac] : [])
        var ids: [String: UUID] = [:]
        var sections: [ThreadSection] = []
        var visibleSections: [String: UUID] = [:]
        var placements: [String: (section: UUID?, position: Int)] = [:]
        if let directory = state.directory {
            for (index, id) in directory.pinned.enumerated() { placements[id] = (nil, index) }
            for section in directory.sections {
                let id = sectionIDs[section.id] ?? UUID()
                visibleSections[section.id] = id
                sections.append(ThreadSection(id: id, name: section.name))
                for (index, member) in section.members.enumerated() where placements[member] == nil {
                    placements[member] = (id, index)
                }
            }
        }
        sectionIDs = visibleSections
        if let id = state.selected, recent.last != id {
            recent.removeAll { $0 == id }
            recent.append(id)
            if recent.count > 24 { itemIDs.removeValue(forKey: recent.removeFirst()) }
        }
        let threads = state.threads.map { row in
            let thread = threadIDs[row.id] ?? UUID()
            ids[row.id] = thread
            @MainActor func item(_ id: String) -> UUID {
                if let uuid = itemIDs[row.id]?[id] { return uuid }
                let uuid = UUID()
                if row.id == state.selected { itemIDs[row.id, default: [:]][id] = uuid }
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
                case .tool(let id, let summary, let output):
                    Entry(.activity(summary: summary, detail: output ?? ""), id: item("item/" + id))
                case .notice(let id, let text): Entry(.status(text), id: item("status/" + id))
                }
            }
            let summary = state.directory?.entries[row.id]
            let placement = placements[row.id]
            let pinned = summary == nil ? row.pinned : (placement != nil && placement?.section == nil)
            let title = summary.flatMap { $0.updatedAt >= row.updatedAt ? $0.title : nil } ?? row.title
            return Conversation(
                id: thread, project: summary?.project ?? state.project, title: title, age: row.age,
                pinned: pinned, sectionID: placement?.section, archived: summary?.archived ?? false,
                directoryEntry: summary, pinnedPosition: pinned ? placement?.position : nil,
                sectionPosition: pinned ? nil : placement?.position,
                draft: draft(row.input, model: row.model, owner: row.owner), entries: entries, phase: phase,
                changes: row.files.map { FileChange(path: $0.path, patch: $0.patch, preexisting: $0.before) },
                reviewNotice: row.reviewNotice, needsReview: row.needsReview)
        }
        threadIDs = ids
        for id in recent where ids[id] == nil { itemIDs[id] = nil }
        recent.removeAll { ids[$0] == nil }
        return (
            account, draft(state.fresh, model: state.initialModel ?? "Default"), threads, sections,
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
        guard !state.browsing, state.acceptsDraftEdits else { return }
        send(.edit(state.selected, value.input))
    }

    func serverID(for thread: UUID) -> String? {
        threadIDs.first { $0.value == thread }?.key
    }

    func sectionID(for section: UUID) -> String? {
        sectionIDs.first { $0.value == section }?.key
    }

    func confirmSection(_ temporary: String, as id: String) {
        // Keep the UUID used by the row, keyboard focus, drag and name editor.
        if let viewID = sectionIDs.removeValue(forKey: temporary) { sectionIDs[id] = viewID }
    }
}
