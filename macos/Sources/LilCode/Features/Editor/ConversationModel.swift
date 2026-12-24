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
    case send, stop, retryPending
    case retry(UUID)
    case respond(UUID, Approval, Bool)
}

@MainActor final class ConversationModel {
    private enum Source {
        case scripted(any ConversationSamples)
        case connected(WindowConnection)
    }

    let conversations = ConversationFeature()
    private let source: Source
    var connection: WindowConnection? {
        guard case .connected(let connection) = source else { return nil }
        return connection
    }
    private(set) var updates: WindowUpdates?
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

    init(client: any ConversationSamples, history: [Conversation]? = nil, updates: WindowUpdates? = nil) {
        source = .scripted(client)
        self.updates = updates
        threads = history ?? client.history
        accounts = client.accounts
        project = client.projects.first ?? ""
        conversations.bind(.streaming(client, updates: updates))
        conversations.receive = { [weak self] in self?.accept($0) }
        conversations.rejected = { [weak self] thread in
            guard let self, let thread, let id = UUID(uuidString: thread), let i = index(id) else { return }
            threads[i].draft.access = .none
        }
        conversations.changed = { [weak self] in
            self?.observeUpdates()
            self?.changed()
        }
    }

    init(connection: WindowConnection) {
        source = .connected(connection)
        project = connection.state.project
        threads = []
        accounts = []
        conversations.stillShowing = { [weak self] context in
            guard let self, !browsing, self.connection?.state.locked == false,
                let id = selected, id == context.current?.id,
                case .respond(let approval, _) = context.intent
            else { return false }
            return current?.phase == .waiting(approval)
        }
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
        guard !browsing, !conversations.busy, (thread?.phase ?? .idle).canSend, Draft.hasMessage(text),
            permits(thread?.draft ?? fresh)
        else { return false }
        if let state = connection?.state { return !state.locked && state.canSend }
        return available
    }

    var canStop: Bool {
        guard !browsing, !conversations.busy, let current, !current.phase.canSend else { return false }
        if let state = connection?.state { return !state.locked && state.canStop }
        return true
    }

    var canRetry: Bool {
        guard !browsing, !conversations.busy, available, let current, case .failed = current.phase,
            let input = current.submitted
        else { return false }
        return permits(input)
    }

    func canRespond(allow: Bool) -> Bool {
        guard !browsing, !conversations.busy, case .waiting = current?.phase else { return false }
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
            guard canSend(draft.text) else { return }
            return performTurn(.send, input: draft)
        case .retryPending:
            guard !browsing, connection?.state.recovery == .retry, permits(draft) else { return }
            return performTurn(.retryPending, input: draft)
        case .retry(let id):
            guard selected == id, canRetry, let input = current?.submitted else { return }
            return performTurn(.retryFailed, input: input)
        case .stop:
            guard canStop else { return }
            return performTurn(.stop, input: Draft())
        case .respond(let id, let approval, let allow):
            guard selected == id, canRespond(allow: allow), let current,
                current.phase == .waiting(approval)
            else { return }
            // A decision belongs to the submitted turn, never the next draft.
            var input = current.submitted ?? Draft(identity: current.draft.identity)
            input.text = ""
            return performTurn(.respond(approval, allow), input: input)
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

    private func performTurn(_ intent: TurnContext.Intent, input: Draft) {
        let state = connection?.state
        let thread = current
        let id: String?
        if let connection {
            id = connection.state.selected
            guard selected.flatMap(connection.serverID(for:)) == id else { return }
        } else {
            id = selected?.uuidString
        }
        let head = state?.threads.first { $0.id == id }?.headTurnID
        conversations.perform(
            TurnContext(
                intent: intent, threadID: id, current: thread, project: project, input: input,
                initialModel: state == nil ? input.identity.model : state?.initialModel, headTurnID: head))
    }

    func observeUpdates() {
        guard let updates else { return }
        if let replacement = updates.switchScope(to: draft.identity, saving: threads) {
            threads = replacement
        }
        updates.observe(connected: available) { [weak self] changes in self?.apply(changes) }
    }

    func closeUpdates() {
        conversations.disconnect()
        updates?.close()
        updates = nil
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

    private func accept(_ receipt: ConversationReceipt) {
        guard case .stream(let next, let events, let newMessage) = receipt.update else { return }
        let id = next.id
        if let i = index(id) {
            if newMessage {
                threads.remove(at: i)
                threads.insert(next, at: 0)
            } else {
                threads[i] = next
            }
        } else {
            fresh = Draft()
            threads.insert(next, at: 0)
            selected = id
        }
        guard let events else {
            conversations.streams.cancel(id)
            return
        }
        var position: Int?
        conversations.streams.start(id, events: events) { [weak self] event in
            guard let self, let i = index(id, hint: position) else { return .ended }
            position = i
            let change = threads[i].apply(event)
            switch change {
            case .content: outputChanged(id)
            case .refresh: changed()
            case .ended:
                if case .finished = event { threads[i].unread = selected != id }
                changed()
            }
            return change
        }
    }
}
