import Foundation

enum Command {
    case newThread
    case addProject
    case chooseProject(String?)
    case addAccount
    case new(String)
    case select(UUID)
    case organize(ThreadOrganization)
    case location(Location)
    case branch(String)
    case host(Host)
    case account(String)
    case model(String)
    case connection(String, Host, Bool)
    case access(Access)
    case send, stop
    case retry(UUID)
    case respond(UUID, Approval, Bool)
}

/// One active task per conversation. Each run gets its own token so that
/// cancellation followed by resubmission can't pass late events to another turn.
@MainActor final class ConversationModel {
    private enum Source {
        case scripted(any ConversationClient)
        case connected(WindowConnection)
    }

    private let source: Source
    var connection: WindowConnection? {
        guard case .connected(let connection) = source else { return nil }
        return connection
    }
    private(set) var updates: WindowUpdates?
    private var tasks: [UUID: (token: UUID, task: Task<Void, Never>)] = [:]
    // A connected window already owns its other drafts outside the projection.
    // Only the local project picker needs a cache of inactive projects.
    private var inactive: [String: Draft] = [:]
    private var fresh = Draft()
    private(set) var threads: [Conversation]
    private(set) var sections: [ThreadSection] = []
    private(set) var accounts: [Account]
    private(set) var selected: UUID?
    private(set) var project: String
    var projects: [String] {
        switch source {
        case .scripted(let client): client.projects
        case .connected(let connection): connection.state.projectID == nil ? [] : [project]
        }
    }
    var branches: [String] {
        switch source {
        case .scripted(let client): client.branches(in: project)
        case .connected(let connection): connection.state.branches
        }
    }
    var current: Conversation? {
        guard let selected else { return nil }
        return threads.first { $0.id == selected }
    }
    var changed: () -> Void = {}
    var outputChanged: (UUID) -> Void = { _ in }

    init(client: any ConversationClient, history: [Conversation]? = nil, updates: WindowUpdates? = nil) {
        source = .scripted(client)
        self.updates = updates
        threads = history ?? client.history
        accounts = client.accounts
        project = client.projects.first ?? ""
    }

    init(connection: WindowConnection) {
        source = .connected(connection)
        project = connection.state.project
        threads = []
        accounts = []
        apply(connection.state)
    }

    func apply(_ state: ConnectedState) {
        guard let connection else { return }
        connection.state = state
        project = state.project
        let projection = connection.projectWindow()
        accounts = [projection.account]
        fresh = projection.fresh
        threads = projection.threads
        sections = projection.sections
        selected = projection.selected
        changed()
    }

    var draft: Draft {
        get { current?.draft ?? fresh }
        set {
            guard !browsing else { return }
            var value = newValue
            if let state = connection?.state, state.locked {
                // While checking a harness or folder, only text can change in the fresh editor.
                guard state.acceptsDraftEdits, state.selected == nil else { return }
                value = fresh
                value.text = newValue.text
            }
            if let i = threads.firstIndex(where: { $0.id == selected }) {
                threads[i].draft = value
            } else {
                fresh = value
            }
            connection?.edit(value)
        }
    }

    var hasProject: Bool {
        if let connection { return connection.state.projectID != nil }
        return project != "No Project"
    }
    var browsing: Bool { connection?.state.browsing ?? (current?.archived == true) }
    var canChooseAccess: Bool { connection?.state.canChooseAccess ?? (hasProject && !browsing) }
    var accessOptions: [Access] {
        guard let state = connection?.state else { return Access.allCases }
        guard state.projectID != nil else { return [.none] }
        return state.canRequestApproval ? Access.allCases : [.none, .readOnly]
    }
    var canChooseLocation: Bool {
        // The standalone picker can preview a branch without a project grant.
        selected == nil && canChooseAccess && (connection == nil || draft.access != .none)
    }

    func permits(_ value: Draft) -> Bool {
        let state = connection?.state
        return value.input.isAllowed(
            isReply: selected != nil, hasProject: hasProject,
            canApprove: state?.canRequestApproval ?? true)
    }

    func canSend(_ text: String) -> Bool {
        let thread = current
        guard (thread?.phase ?? .idle).canSend, Draft.hasMessage(text), permits(thread?.draft ?? fresh)
        else { return false }
        if let state = connection?.state { return !state.locked && state.canSend }
        return available
    }

    var canStop: Bool {
        guard let current, !current.phase.canSend else { return false }
        if let state = connection?.state { return !state.locked && state.canStop }
        return true
    }

    func canRespond(allow: Bool) -> Bool {
        guard case .waiting = current?.phase else { return false }
        if let state = connection?.state { return !state.locked && state.canDecide }
        return !allow || available
    }

    /// Buttons, shortcuts, the simulation and Pixelbook enter through the same
    /// command checks. Connected effects use server IDs and await a new snapshot.
    func perform(_ command: Command) {
        guard connection?.state.locked != true else { return }
        switch command {
        case .newThread:
            if let connection {
                connection.send(.select(nil))
                return
            }
            select(nil, in: "No Project")
        case .addProject:
            guard selected == nil else { return }
            connection?.send(.addProject)
            return
        case .chooseProject(let id):
            guard selected == nil else { return }
            if let connection {
                guard id != connection.state.projectID,
                    id == nil || connection.state.projects.contains(where: { $0.id == id })
                else { return }
                connection.send(.chooseProject(id))
                return
            }
            let name = id ?? "No Project"
            guard name != project, id == nil || projects.contains(name) else { return }
            let source = fresh
            if !source.text.isEmpty {
                fresh = Draft()
            }
            select(nil, in: name)
            if !source.text.isEmpty {
                fresh = Draft(text: source.text, identity: source.identity)
            }
        case .addAccount:
            connection?.send(.addAccount)
            return
        case .new(let name):
            if let connection {
                if name == project { connection.send(.select(nil)) }
                return
            }
            guard projects.contains(name) else { return }
            select(nil, in: name)
        case .select(let id):
            guard let i = index(id) else { return }
            if let connection {
                if let thread = connection.serverID(for: id) { connection.send(.select(thread)) }
                return
            }
            select(id, in: threads[i].project)
            threads[i].unread = false
        case .organize(let change):
            if let connection {
                guard var directory = connection.state.directory else { return }
                let edits = change.changes(using: connection, sections: sections)
                for edit in edits { guard directory.apply(edit) else { return } }
                for edit in edits { connection.send(.organize(edit)) }
                return
            }
            guard change.apply(threads: &threads, sections: &sections) else { return }
        case .connection(let id, let host, let enabled):
            guard connection == nil, let i = accounts.firstIndex(where: { $0.id == id }) else { return }
            if enabled {
                accounts[i].connected.insert(host)
            } else {
                accounts[i].connected.remove(host)
            }
        case .host(let value):
            guard connection == nil, selected == nil else { return }
            draft.identity.host = value
        case .account(let id):
            if let connection {
                let state = connection.state
                guard id != state.accountID, state.accounts.contains(where: { $0.id == id }) else { return }
                connection.send(.chooseAccount(id))
                return
            }
            guard selected == nil, let choice = accounts.first(where: { $0.id == id }),
                let first = choice.models.first
            else { return }
            if choice.id != draft.identity.accountID {
                draft.identity = Identity(
                    accountID: id, provider: choice.provider, host: draft.identity.host, model: first)
            }
        case .model(let name):
            guard connection == nil, account?.models.contains(name) == true else { return }
            draft.identity.model = name
        case .branch(let value):
            guard canChooseLocation, branches.contains(value) else { return }
            draft.branch = value
        case .location(let value):
            guard canChooseLocation else { return }
            draft.location = value
        case .access(let access):
            guard canChooseAccess, accessOptions.contains(access) else { return }
            var next = draft
            next.access = access
            if access == .none && selected == nil {
                next.location = .local
                next.branch = connection == nil ? "main" : "HEAD"
            }
            draft = next
        case .send:
            let input = draft
            guard canSend(input.text) else { return }
            if let connection {
                connection.send(.send(connection.state.selected))
                return
            }
            submit(input)
        case .retry(let id):
            guard connection == nil, selected == id, available, let i = index(id), case .failed = threads[i].phase,
                let input = threads[i].submitted
            else { return }
            var next = threads[i]
            next.entries.append(Entry(.status("Retrying"), turn: TurnRecord(outcome: .running, started: Date())))
            if start(&next, input: input) { threads[i] = next }
        case .stop:
            guard canStop, let selected, let i = index(selected) else { return }
            if let connection {
                if let thread = connection.state.selected { connection.send(.stop(thread)) }
                return
            }
            stop(i)
        case .respond(let id, let approval, let allow):
            guard canRespond(allow: allow), selected == id, let i = index(id),
                threads[i].phase == .waiting(approval)
            else { return }
            if let connection {
                guard let thread = connection.state.selected, connection.serverID(for: id) == thread,
                    let request = approval.serverID, let details = approval.details
                else { return }
                connection.send(.decide(thread: thread, approval: request, details: details, allow: allow))
                return
            }
            let result = allow ? "Approved once" : "Declined"
            var next = threads[i]
            next.entries.append(Entry(.status("\(result) · \(approval.action)")))
            var input = next.submitted ?? next.draft
            input.text = ""
            if start(&next, input: input, decision: (approval, allow)) { threads[i] = next }
        }
        observeUpdates()
        changed()
    }

    private func select(_ id: UUID?, in name: String) {
        guard selected != id || project != name else { return }
        // The sample's thread owns its checkout just like a connected thread.
        if !Draft.hasMessage(draft.text) {
            if let selected, let i = index(selected) {
                threads[i].draft.access = .none
            } else {
                fresh = Draft(text: fresh.text, identity: fresh.identity)
            }
        }
        selected = id
        guard project != name else { return }
        inactive[project] = fresh
        fresh = inactive.removeValue(forKey: name) ?? Draft()
        project = name
    }

    private func submit(_ input: Draft) {
        let position = selected.flatMap { index($0) }
        var next: Conversation
        if let position {
            next = threads[position]
        } else {
            let text = input.text.trimmingCharacters(in: .whitespacesAndNewlines)
            let title = String(text.prefix(72)).replacingOccurrences(of: "\n", with: " ")
            next = Conversation(project: project, title: title, draft: input)
        }
        next.draft.text = ""
        next.draft.access = .none
        next.submitted = input
        next.entries.append(Entry(.prompt(input.text)))
        next.age = "now"
        guard start(&next, input: input) else {
            // A competing reply changed the conversation. As with a stale
            // server turn, keep the text and require a new access choice.
            if let position { threads[position].draft.access = .none }
            return
        }
        if let position { threads.remove(at: position) } else { fresh = Draft() }
        threads.insert(next, at: 0)
        selected = next.id
    }

    func observeUpdates() {
        guard let updates else { return }
        if let replacement = updates.switchScope(to: draft.identity, saving: threads) {
            threads = replacement
        }
        updates.observe(connected: available) { [weak self] changes in self?.apply(changes) }
    }

    func closeUpdates() {
        updates?.close()
        updates = nil
    }

    private func stop(_ i: Int) {
        var next = threads[i]
        next.phase = .idle
        let notice = Entry(.status("Stopped"))
        next.finishTurn(.stopped(notice: notice.id))
        next.entries.append(notice)
        guard updates?.publish(next, turn: nil) != false else { return }
        tasks.removeValue(forKey: next.id)?.task.cancel()
        threads[i] = next
    }

    private func apply(_ changes: [ThreadUpdate]) {
        var refresh = false
        var additions: [Conversation] = []
        let positions = Dictionary(uniqueKeysWithValues: threads.indices.map { (threads[$0].id, $0) })
        for update in changes {
            guard let i = positions[update.id] else {
                var thread = Conversation(
                    id: update.id, project: update.project, title: update.title,
                    draft: Draft(identity: update.identity))
                thread.apply(update)
                thread.unread = true
                additions.append(thread)
                continue
            }
            if threads[i].phase != update.phase || threads[i].changes != update.changes
                || threads[i].title != update.title || threads[i].age != "now"
                || (selected != update.id && !threads[i].unread)
            {
                refresh = true
            }
            threads[i].apply(update)
            threads[i].unread = selected != update.id
            if !refresh && selected == update.id { outputChanged(update.id) }
        }
        if !additions.isEmpty { threads.insert(contentsOf: additions.reversed(), at: 0) }
        if refresh || !additions.isEmpty { changed() }
    }

    private func index(_ id: UUID, hint: Int? = nil) -> Int? {
        // A new turn can move a conversation. Only reuse a known position
        // while it still identifies this exact stream's conversation.
        if let hint, threads.indices.contains(hint), threads[hint].id == id { return hint }
        return threads.firstIndex { $0.id == id }
    }

    /// Commit a scripted turn only after the workspace accepts its revision.
    /// Another window may have answered or sent from the same thread first.
    private func start(_ next: inout Conversation, input: Draft, decision: (Approval, Bool)? = nil) -> Bool {
        let id = next.id
        let turn = Turn(threadID: id, project: project, input: input, decision: decision)
        guard !next.archived else { return false }
        if let start = next.turnStart, next.entries[start].turn == nil {
            next.entries[start].turn = TurnRecord(outcome: .running, started: Date())
        }
        next.phase = .streaming
        if let updates { return updates.publish(next, turn: turn) }
        guard case .scripted(let client) = source else { return false }
        let token = UUID()
        let stream = client.run(turn)
        let task = Task { [weak self] in
            var position: Int?
            for await event in stream {
                guard let self, self.tasks[id]?.token == token, let i = self.index(id, hint: position) else { return }
                position = i
                switch threads[i].apply(event) {
                case .content: outputChanged(id)
                case .refresh: changed()
                case .ended:
                    tasks[id] = nil
                    changed()
                    return
                }
            }
            guard let self, self.tasks[id]?.token == token, let i = self.index(id) else { return }
            self.tasks[id] = nil
            self.threads[i].complete()
            self.threads[i].unread = self.selected != id
            self.changed()
        }
        tasks[id] = (token, task)
        return true
    }
}
