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

    private struct Scope: Hashable {
        let account: String
        let project: String?
    }
    private var saved: [Scope: ConnectedState] = [:]
    private weak var example: ComponentExample?
    let model: ConversationModel

    init(
        account: ConnectedState.Account = codex, project: ConnectedState.Project? = nil,
        input: ConnectedState.Input = .init(), firstRun: Bool = false
    ) {
        var state = Self.start(firstRun ? Self.none : account, project)
        state.accounts = firstRun ? [] : [Self.codex, Self.claude, Self.api]
        state.projects = project == nil ? [] : Array(Self.folders.prefix(2))
        state.fresh = input
        let connection = WindowConnection(state)
        model = ConversationModel(connection: connection)
        connection.send = { [weak self] in self?.receive($0) }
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
        state.harnesses = Self.harnesses
        state.freshIdentity = UUID()
        return state
    }

    private func receive(_ intent: WindowIntent) {
        guard let connection = model.connection else { return }
        var state = connection.state
        switch intent {
        case .edit(let id, let input):
            if let id, let index = state.threads.firstIndex(where: { $0.id == id }) {
                state.threads[index].input = input
            } else if id == nil {
                state.fresh = input
            }
            // The editor already reflects this change. Avoid refreshing it mid-keystroke.
            connection.state = state
            return
        case .addProject:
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
            if state.selected != id { Self.clearEmptyChoices(in: &state) }
            state.selected = id
        case .send(let id):
            Self.submit(id, in: &state)
        case .decide(let id, _, _, let allow):
            guard let i = state.threads.firstIndex(where: { $0.id == id }) else { return }
            state.threads[i].status = .idle
            state.threads[i].messages.append(
                .notice(id: UUID().uuidString, text: allow ? "Approved once" : "Declined"))
        default: return
        }
        if let row = state.threads.first(where: { $0.id == state.selected }), case .approval = row.status {
            state.canDecide = true
            state.canSend = false
        } else {
            state.canDecide = false
            state.canSend = state.hasAccount
        }
        model.apply(state)
    }

    private func switchTo(_ state: ConnectedState, accountID: String, projectID: String?) {
        guard let account = (state.accounts + [Self.none]).first(where: { $0.id == accountID }) else { return }
        let folder = state.projects.first { $0.id == projectID }
        guard projectID == nil || folder != nil else { return }
        let origin = Scope(account: state.accountID, project: state.projectID)
        saved[origin] = state
        var target = saved[Scope(account: accountID, project: projectID)] ?? Self.start(account, folder)
        target.accounts = state.accounts
        target.projects = state.projects
        Self.clearEmptyChoices(in: &target)
        if accountID != state.accountID {
            target.selected = nil
            if state.selected == nil {
                target.fresh = state.fresh
                target.freshIdentity = state.freshIdentity
                saved[origin]?.fresh = .init()
            }
        }
        if !state.hasAccount && state.projectID != projectID { target.fresh = .init(text: state.fresh.text) }
        model.apply(target)
    }

    /// Only an unsent message restores its access choice on a later visit.
    /// Existing threads keep their location even when the editor is empty.
    private static func clearEmptyChoices(in state: inout ConnectedState) {
        if state.fresh.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            state.fresh = .init(text: state.fresh.text)
        }
        for index in state.threads.indices
        where state.threads[index].input.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            state.threads[index].input.access = .none
        }
    }

    private static func submit(_ id: String?, in state: inout ConnectedState) {
        if id == nil {
            var row = ConnectedState.Row(
                id: UUID().uuidString, title: String(state.fresh.text.prefix(56)), model: "Default")
            row.input = state.fresh
            state.threads.insert(row, at: 0)
            state.selected = row.id
            state.fresh = .init()
        }
        guard let index = state.threads.firstIndex(where: { $0.id == state.selected }) else { return }
        var row = state.threads[index]
        row.messages.append(.prompt(id: UUID().uuidString, text: row.input.text))
        row.input.text = ""
        if row.input.access == .ask, let path = state.projectPath {
            row.status = .approval(
                id: UUID().uuidString, summary: "Run swift test", folder: path, details: "swift test")
        } else {
            row.messages.append(.reply(id: UUID().uuidString, text: "Sample message received in Pixelbook."))
        }
        row.input.access = .none
        state.threads[index] = row
    }
}
