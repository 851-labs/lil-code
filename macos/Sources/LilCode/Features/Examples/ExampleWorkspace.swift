import Foundation

/// Drive the same window intents as the app without opening a folder, looking
/// up credentials or starting a service. Every section gets its own snapshots.
@MainActor final class ExampleWorkspace {
    static let codex = ConnectedState.Account(id: "codex", name: "Codex", provider: "Codex", subscription: true)
    static let claude = ConnectedState.Account(
        id: "claude", name: "Claude Code", provider: "Claude Code", subscription: true)
    static let api = ConnectedState.Account(id: "api", name: "Studio", provider: "Codex", subscription: false)
    static let none = ConnectedState.Account(id: "", name: "", provider: "", subscription: false)
    static let harnesses: [ConnectedState.Harness] = [
        .init(id: "codex", name: "Codex", setup: .subscription),
        .init(id: "claude", name: "Claude Code", setup: .subscription),
        .init(id: "opencode", name: "OpenCode", setup: .key),
    ]
    static let fieldbook = ConnectedState.Project(id: "work", name: "Fieldbook", path: "/Samples/Work/Fieldbook")
    static let folders = [
        fieldbook,
        ConnectedState.Project(id: "home", name: "Fieldbook", path: "/Samples/Home/Fieldbook"),
        ConnectedState.Project(id: "chats", name: "Chats", path: "/Samples/Work/Chats"),
    ]

    private var organization: ConversationDirectory?

    private struct Scope: Hashable {
        let account: String
        let project: String?
    }
    private struct Page {
        var state: ConnectedState
        var window: SavedWindow
    }
    private var saved: [Scope: Page] = [:]
    private var displaced: [Scope: [SavedDraft]] = [:]
    private(set) var drafts: WindowDrafts {
        didSet { bindConversations() }
    }
    private weak var example: ComponentExample?
    let model: ConversationModel

    init(
        account: ConnectedState.Account = codex, project: ConnectedState.Project? = nil,
        input: ConnectedState.Input = .init(), firstRun: Bool = false, sampleHistory: Bool = false,
        secondProject: ConnectedState.Project? = nil
    ) {
        var state = Self.start(firstRun ? Self.none : account, project)
        state.accounts = firstRun ? [] : [Self.codex, Self.claude, Self.api]
        state.projects = project == nil ? [] : Array(Self.folders.prefix(2))
        state.fresh = input
        drafts = WindowDrafts(.init(fresh: SavedDraft(input)), writer: .memory)
        let connection = WindowConnection(state)
        model = ConversationModel(connection: connection)
        bindConversations()
        connection.send = { [weak self] in self?.receive($0) }
        if sampleHistory {
            var map = ConnectedState.Row(id: "map", title: "Plan a trail map", model: "Default")
            map.age = "8m"
            map.updatedAt = 2
            map.messages = [
                .prompt(id: "question", text: "What should we include on the trail map?"),
                .reply(id: "answer", text: "Show the river path, the footbridge and a way back to the trailhead."),
            ]
            var keys = ConnectedState.Row(id: "keys", title: "Map shortcuts", model: "Default")
            keys.age = "1h"
            keys.updatedAt = 1
            keys.messages = [
                .prompt(id: "question", text: "How can I move through the list without a mouse?"),
                .reply(
                    id: "answer", text: "Use the up and down arrows to move, then press Return to open a trail."),
            ]
            var other = Self.start(Self.claude, secondProject ?? project)
            other.threads = [keys]
            saved[Scope(account: other.accountID, project: other.projectID)] = Page(state: other, window: .init())
            state.threads = [map]
            drafts.select(map.id)
        }
        show(state)
    }

    func attach(to example: ComponentExample) {
        self.example = example
        example.stop = { [self] in
            model.changed = {}
            model.connection?.send = { _ in }
        }
    }

    private static func start(_ account: ConnectedState.Account, _ project: ConnectedState.Project?)
        -> ConnectedState
    {
        var state = ConnectedState(
            project: project?.name ?? "No project", provider: account.provider, accountID: account.id,
            accountName: account.name, subscription: account.subscription, projectID: project?.id,
            projectPath: project?.path)
        if project != nil { state.branches = ["HEAD", "main", "release"] }
        state.canSend = !account.id.isEmpty
        state.canRequestApproval = project != nil
        state.harnesses = Self.harnesses
        state.freshIdentity = UUID()
        return state
    }

    private func receive(_ intent: WindowIntent) {
        guard let connection = model.connection else { return }
        var state = connection.state
        switch intent {
        case .organize(let edit):
            guard organization?.apply(edit) == true else { return }
        case .edit(let id, let input):
            guard !state.browsing else { return }
            // AppKit already displays the edit. Project it on the next snapshot.
            drafts.edit(input, in: id, hasProject: state.projectID != nil, canApprove: state.canRequestApproval)
            return
        case .addProject:
            guard state.selected == nil else { return }
            guard
                let folder = Self.folders.first(where: { folder in
                    !state.projects.contains { $0.id == folder.id }
                })
            else {
                example?.didChange("All sample projects added")
                return
            }
            state.projects.append(folder)
            switchTo(state, accountID: state.accountID, projectID: folder.id)
            return
        case .chooseProject(let id):
            guard state.selected == nil else { return }
            switchTo(state, accountID: state.accountID, projectID: id)
            return
        case .chooseHarness(let id):
            guard let next = [Self.codex, Self.claude].first(where: { $0.id == id }) else {
                example?.didChange("Set up OpenCode with an API key and model in Accounts")
                return
            }
            state.accounts.append(next)
            switchTo(state, accountID: id, projectID: state.projectID)
            return
        case .chooseAccount(let id):
            switchTo(state, accountID: id, projectID: state.projectID)
            return
        case .addAccount:
            guard
                let next = [Self.codex, Self.claude].first(where: { account in
                    !state.accounts.contains { $0.id == account.id }
                })
            else {
                example?.didChange("Both sample subscriptions are connected")
                return
            }
            state.accounts.append(next)
            example?.didChange("Added \(next.name)")
        case .select(let id):
            if id == nil, state.projectID != nil {
                switchTo(state, accountID: state.accountID, projectID: nil, newThread: true)
                return
            }
            if let id, let entry = state.directory?.entries[id], let account = entry.accountID,
                account != state.accountID || entry.projectID != state.projectID
            {
                switchTo(state, accountID: account, projectID: entry.projectID, threadID: id)
                return
            }
            guard id == nil || state.threads.contains(where: { $0.id == id }) else { return }
            drafts.select(id)
        case .reopenDraft, .recover(.reopenDraft):
            // A gallery example has one editor. Swap its draft instead of
            // creating a second app window, preserving both sides.
            let scope = Scope(account: state.accountID, project: state.projectID)
            guard let draft = displaced[scope]?.popLast() else { return }
            var window = drafts.value.forRecovery
            if let previous = window.adopt(draft) { displaced[scope, default: []].append(previous.fresh) }
            drafts = WindowDrafts(window, writer: .memory)
            state.freshIdentity = UUID()
        default: return
        }
        show(state)
    }

    /// Other harnesses contribute titles to the sidebar. Load a conversation
    /// and its reply draft only after switching to its original account.
    private func show(_ active: ConnectedState) {
        var state = active
        state.threads.removeAll { $0.owner != nil }
        let window = drafts.value
        state.fresh = window.fresh.input
        state.selected = window.selected
        let scope = Scope(account: state.accountID, project: state.projectID)
        let canReopen = displaced[scope]?.isEmpty == false
        state.notice = canReopen ? "Reopen Saved Draft" : nil
        state.recovery = canReopen ? .reopenDraft : nil
        for index in state.threads.indices {
            let row = state.threads[index]
            state.threads[index].headTurnID = String(row.updatedAt)
            state.threads[index].input = window.reply(
                to: row.id, worktree: row.input.worktree, base: row.input.base)
        }
        var sources = Dictionary(uniqueKeysWithValues: state.threads.map { ($0.id, scope) })
        for (other, page) in saved where other != scope {
            guard let account = state.accounts.first(where: { $0.id == other.account }) else { continue }
            for thread in page.state.threads where thread.owner == nil {
                sources[thread.id] = other
                var title = ConnectedState.Row(id: thread.id, title: thread.title, model: thread.model)
                title.owner = account
                title.age = thread.age
                title.input.worktree = thread.input.worktree
                title.updatedAt = thread.updatedAt
                if case .approval = thread.status { title.needsReview = true }
                state.threads.append(title)
            }
        }
        state.threads.sort { $0.updatedAt == $1.updatedAt ? $0.id < $1.id : $0.updatedAt > $1.updatedAt }
        let entries = state.threads.compactMap { row -> ConversationDirectory.Entry? in
            guard let source = sources[row.id] else { return nil }
            let name = state.projects.first { $0.id == source.project }?.name ?? "No Project"
            return .init(
                id: row.id, ownerID: "sample", host: Host.mac.rawValue,
                projectID: source.project, project: name, accountID: source.account,
                provider: row.owner?.provider ?? state.provider, canResume: true, title: row.title,
                archived: false, updatedAt: row.updatedAt, working: false, waiting: row.needsReview,
                worktree: row.input.worktree)
        }
        var directory = ConversationDirectory(
            deviceID: "sample", readerID: "sample", grouping: organization?.grouping ?? .none,
            pinned: organization?.pinned ?? [], sections: organization?.sections ?? [], entries: entries)
        if let organization {
            for (id, entry) in organization.entries where directory.entries[id] != nil {
                directory.entries[id]?.title = entry.title
                directory.entries[id]?.archived = entry.archived
            }
        }
        organization = directory
        state.directory = directory
        if let row = state.threads.first(where: { $0.id == state.selected }), case .approval = row.status {
            state.canDecide = true
            state.canSend = false
        } else {
            state.canDecide = false
            state.canSend = state.hasAccount
        }
        state.browsing = false
        if let id = state.selected, directory.entries[id]?.archived == true {
            state.showArchivedConversation()
        }
        model.apply(state)
    }

    private func switchTo(
        _ state: ConnectedState, accountID: String, projectID: String?, threadID: String? = nil,
        newThread: Bool = false
    ) {
        guard let account = (state.accounts + [Self.none]).first(where: { $0.id == accountID }) else { return }
        let folder = state.projects.first { $0.id == projectID }
        guard projectID == nil || folder != nil else { return }
        let origin = Scope(account: state.accountID, project: state.projectID)
        let destination = Scope(account: accountID, project: projectID)
        guard destination != origin else { return }
        var page = Page(state: state, window: drafts.value.forRecovery)
        page.state.threads.removeAll { $0.owner != nil }
        var target = saved[destination] ?? Page(state: Self.start(account, folder), window: .init())
        target.state.accounts = state.accounts
        target.state.projects = state.projects
        if let threadID {
            guard target.state.threads.contains(where: { $0.id == threadID }) else { return }
            target.window.selected = threadID
        } else if newThread || (projectID != state.projectID && drafts.value.fresh.text.isEmpty) {
            target.window.selected = nil
        } else {
            let moving = state.selected == nil
            let input = moving ? drafts.value.fresh : SavedDraft()
            guard input.requestID == nil else { return }
            let fresh = state.projectID == projectID ? input : SavedDraft(text: input.text)
            if let previous = target.window.adopt(fresh) {
                displaced[destination, default: []].append(previous.fresh)
            }
            if moving {
                target.state.freshIdentity = state.freshIdentity
                page.window.fresh = .init()
            }
        }
        saved[origin] = page
        saved[destination] = nil
        drafts = WindowDrafts(target.window, writer: .memory)
        show(target.state)
    }

    private func bindConversations() {
        let feature = model.conversations
        let client = ConversationClient { [weak connection = model.connection] request in
            guard let state = connection?.state, state.selected == request.threadID else {
                throw ConversationFailure.changed
            }
            return ConversationOperation(immediate: { try Self.reply(to: request, in: state) })
        }
        feature.bind(client, drafts: drafts)
        feature.receive = { [weak connection = model.connection] receipt in
            guard let connection, case .row(let row) = receipt.update else { return }
            var state = connection.state
            state.threads.removeAll { $0.id == row.id }
            state.threads.insert(row, at: 0)
            connection.state = state
        }
        feature.selected = { [weak self] in self?.drafts.select($0) }
        feature.changed = { [weak self] in
            guard let self, let state = model.connection?.state else { return }
            show(state)
        }
    }

    /// Pixelbook returns a finite sample snapshot without starting a service.
    private static func reply(to request: ConversationRequest, in state: ConnectedState) throws
        -> ConversationReceipt
    {
        let existing = state.threads.first { $0.id == request.threadID && $0.owner == nil }
        var row: ConnectedState.Row
        switch request.action {
        case .submit(let draft):
            if request.threadID != nil {
                guard let existing, existing.headTurnID == draft.expectedHeadTurnID else {
                    throw ConversationFailure.staleTurn
                }
                row = existing
            } else {
                row = .init(id: UUID().uuidString, title: String(draft.text.prefix(56)), model: "Default")
                row.input = draft.input
            }
            row.updatedAt = (state.threads.map(\.updatedAt).max() ?? 0) + 1
            row.age = "Now"
            row.messages.append(.prompt(id: UUID().uuidString, text: draft.text))
            if draft.access == .edit, let path = state.projectPath {
                row.status = .approval(
                    id: UUID().uuidString, summary: "Run swift test", folder: path, details: "swift test")
            } else {
                row.messages.append(.reply(id: UUID().uuidString, text: "Sample message received in Pixelbook."))
            }
        case .decide(let approval, let details, let allow):
            guard let existing, case .approval(let current, _, _, let shown) = existing.status,
                current.utf8.elementsEqual(approval.utf8), shown.utf8.elementsEqual(details.utf8)
            else { throw ConversationFailure.changed }
            row = existing
            row.status = .idle
            row.messages.append(.notice(id: UUID().uuidString, text: allow ? "Approved once" : "Declined"))
        case .stop:
            guard let existing else { throw ConversationFailure.changed }
            row = existing
            row.status = .idle
            row.messages.append(.notice(id: UUID().uuidString, text: "Stopped"))
        }
        var receipt = ConversationReceipt(threadID: row.id)
        receipt.update = .row(row)
        return receipt
    }
}
