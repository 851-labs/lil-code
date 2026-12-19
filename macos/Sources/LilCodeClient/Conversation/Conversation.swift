import Foundation

enum Location: String, CaseIterable {
    case local = "Local"
    case worktree = "New Worktree"
}

enum Access: String, CaseIterable {
    case ask = "Ask before edits"
    case readOnly = "Read only"
}

struct Draft {
    var text = ""
    var location = Location.local
    var branch = "main"
    var access = Access.ask
    var identity = Identity(accountID: "work", provider: "Codex", host: .mac, model: "Standard")
}

struct Approval: Equatable, Identifiable {
    let id = UUID()
    let action: String
    let folder: String
}

enum Block: Equatable {
    case prompt(String)
    case reply(String)
    case code(file: String, source: String)
    case activity(summary: String, detail: String)
    case status(String)
    case work(CodexWork)
}

struct Entry: Identifiable {
    let id: UUID
    var block: Block
    var turn: TurnRecord?
    init(_ block: Block, id: UUID = UUID(), turn: TurnRecord? = nil) {
        self.id = id
        self.block = block
        self.turn = turn
    }
}

enum Phase: Equatable {
    case idle, streaming
    case waiting(Approval)
    case failed(String)

    var canSend: Bool {
        switch self {
        case .idle, .failed: return true
        case .waiting, .streaming: return false
        }
    }
}

struct Conversation: Identifiable {
    let id = UUID()
    let project: String
    let title: String
    var age = "now"
    var pinned = false
    var sectionID: UUID?
    var archived = false
    var draft = Draft()
    var entries: [Entry] = []
    var workRevision: UInt64 = 0
    var phase = Phase.idle
    var unread = false
    var submitted: Draft?
    var changes: [FileChange] = []

    var locationLabel: String { draft.location == .local ? "Local" : "Worktree" }
}

struct Turn {
    let threadID: UUID
    let project: String
    let input: Draft
    let decision: (Approval, Bool)?
}

enum Event {
    case append(Block)
    case work(UUID, CodexWork)
    case delta(String)
    case request(Approval)
    case change(FileChange)
    case failed(String)
}

@MainActor protocol ConversationClient {
    var projects: [String] { get }
    func branches(in project: String) -> [String]
    var history: [Conversation] { get }
    var accounts: [Account] { get }
    func run(_ turn: Turn) -> AsyncStream<Event>
}

enum Command {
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
    private let client: any ConversationClient
    private var tasks: [UUID: (token: UUID, task: Task<Void, Never>)] = [:]
    private var drafts: [String: Draft] = [:]
    private(set) var threads: [Conversation]
    private(set) var sections: [ThreadSection] = []
    private(set) var accounts: [Account]
    private(set) var selected: UUID?
    private(set) var project: String
    var projects: [String] { client.projects }
    var branches: [String] { client.branches(in: project) }
    var current: Conversation? { threads.first { $0.id == selected } }
    var changed: () -> Void = {}
    var outputChanged: (UUID) -> Void = { _ in }

    init(client: any ConversationClient) {
        self.client = client
        threads = client.history
        accounts = client.accounts
        project = client.projects.first ?? ""
    }

    var draft: Draft {
        get { current?.draft ?? drafts[project] ?? Draft() }
        set {
            if let i = threads.firstIndex(where: { $0.id == selected }) {
                threads[i].draft = newValue
            } else {
                drafts[project] = newValue
            }
        }
    }

    func perform(_ command: Command) {
        switch command {
        case .new(let name):
            guard projects.contains(name) else { return }
            project = name
            selected = nil
        case .select(let id):
            guard let i = index(id) else { return }
            selected = id
            project = threads[i].project
            threads[i].unread = false
        case .organize(let change):
            guard change.apply(threads: &threads, sections: &sections) else { return }
            if case .archive(let id, true) = change, selected == id { selected = nil }
        case .connection(let id, let host, let enabled):
            guard let i = accounts.firstIndex(where: { $0.id == id }) else { return }
            if enabled {
                accounts[i].connected.insert(host)
            } else {
                accounts[i].connected.remove(host)
            }
        case .host(let value):
            guard selected == nil else { return }
            draft.identity.host = value
        case .account(let id):
            guard selected == nil, let choice = accounts.first(where: { $0.id == id }),
                let first = choice.models.first
            else { return }
            if choice.id != draft.identity.accountID {
                draft.identity = Identity(
                    accountID: id, provider: choice.provider, host: draft.identity.host, model: first)
            }
        case .model(let name):
            guard account?.models.contains(name) == true else { return }
            draft.identity.model = name
        case .branch(let value):
            guard selected == nil, branches.contains(value) else { return }
            draft.branch = value
        case .location(let value):
            guard selected == nil else { return }
            draft.location = value
        case .access(let value):
            draft.access = value
        case .send:
            let input = draft
            let text = input.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard available, !text.isEmpty, (current?.phase ?? .idle).canSend else { return }
            if let selected, let i = index(selected) {
                threads.insert(threads.remove(at: i), at: 0)
            } else {
                let title = String(text.prefix(72)).replacingOccurrences(of: "\n", with: " ")
                threads.insert(Conversation(project: project, title: title, draft: input), at: 0)
                selected = threads[0].id
                drafts[project] = nil
            }
            threads[0].draft.text = ""
            threads[0].submitted = input
            threads[0].entries.append(Entry(.prompt(text)))
            threads[0].age = "now"
            start(0, Turn(threadID: threads[0].id, project: project, input: input, decision: nil))
        case .retry(let id):
            guard selected == id, available, let i = index(id), case .failed = threads[i].phase,
                let input = threads[i].submitted
            else { return }
            threads[i].entries.append(
                Entry(.status("Retrying"), turn: TurnRecord(outcome: .running, started: Date())))
            start(i, Turn(threadID: id, project: project, input: input, decision: nil))
        case .stop:
            guard let selected, let i = index(selected), !threads[i].phase.canSend else { return }
            tasks.removeValue(forKey: selected)?.task.cancel()
            threads[i].phase = .idle
            let notice = Entry(.status("Stopped"))
            threads[i].finishTurn(.stopped(notice: notice.id))
            threads[i].entries.append(notice)
        case .respond(let id, let approval, let allow):
            guard !allow || available, selected == id, let i = index(id), threads[i].phase == .waiting(approval)
            else { return }
            let result = allow ? "Approved once" : "Declined"
            threads[i].entries.append(Entry(.status("\(result) · \(approval.action)")))
            var input = threads[i].submitted ?? threads[i].draft
            input.text = ""
            start(i, Turn(threadID: id, project: project, input: input, decision: (approval, allow)))
        }
        changed()
    }

    private func index(_ id: UUID) -> Int? { threads.firstIndex { $0.id == id } }

    private func start(_ i: Int, _ turn: Turn) {
        let id = threads[i].id
        threads[i].archived = false
        let token = UUID()
        if let start = threads[i].turnStart, threads[i].entries[start].turn == nil {
            threads[i].entries[start].turn = TurnRecord(outcome: .running, started: Date())
        }
        threads[i].phase = .streaming
        let stream = client.run(turn)
        let task = Task { [weak self] in
            for await event in stream {
                guard let self, self.tasks[id]?.token == token, let i = self.index(id) else { return }
                switch event {
                case .append(let block):
                    threads[i].endCompaction()
                    threads[i].entries.append(Entry(block))
                case .work(let item, let work): threads[i].receive(work, id: item)
                case .delta(let text):
                    threads[i].endCompaction()
                    if case .reply(let old) = threads[i].entries.last?.block {
                        let last = threads[i].entries.count - 1
                        threads[i].entries[last].block = .reply(old + text)
                    } else {
                        threads[i].entries.append(Entry(.reply(text)))
                    }
                case .change(let change):
                    threads[i].changes.removeAll { $0.id == change.id }
                    threads[i].changes.append(change)
                    changed()
                    continue
                case .failed(let reason):
                    threads[i].finishTurn(.failed)
                    threads[i].phase = .failed(reason)
                    tasks[id] = nil
                    changed()
                    return
                case .request(let approval):
                    threads[i].endCompaction()
                    threads[i].phase = .waiting(approval)
                    tasks[id] = nil
                    changed()
                    return
                }
                outputChanged(id)
            }
            guard let self, self.tasks[id]?.token == token, let i = self.index(id) else { return }
            self.tasks[id] = nil
            self.threads[i].finishTurn(.completed)
            self.threads[i].phase = .idle
            self.threads[i].unread = self.selected != id
            self.changed()
        }
        tasks[id] = (token, task)
    }
}
