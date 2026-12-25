import Foundation

struct UpdateScope: Hashable, Sendable {
    let server: Host
    let account: String
    let grant: String

    init(_ identity: Identity, grant: String) {
        server = identity.host
        account = identity.accountID
        self.grant = grant
    }
}

/// Only published conversation content crosses a window boundary. A draft, text
/// selection, navigation history and the local copy of a request stay with its owner.
struct ThreadUpdate: Sendable {
    let id: UUID
    let project: String
    let title: String
    let identity: Identity
    let entries: [Entry]
    let workRevision: UInt64
    let phase: Phase
    let changes: [FileChange]

    init(_ thread: Conversation) {
        id = thread.id
        project = thread.project
        title = thread.title
        identity = thread.draft.identity
        entries = thread.entries
        workRevision = thread.workRevision
        phase = thread.phase
        changes = thread.changes
    }
}

extension Conversation {
    mutating func apply(_ update: ThreadUpdate) {
        // Only the authoring window has the submitted input. A newer turn
        // from a peer must never inherit an older prompt or its access.
        if submitted != nil,
            entries.last(where: \.startsTurn)?.id != update.entries.last(where: \.startsTurn)?.id
        {
            submitted = nil
        }
        title = update.title
        entries = update.entries
        workRevision = update.workRevision
        changes = update.changes
        phase = update.phase
        age = "now"
    }
}

struct WorkspaceSnapshot: Sendable {
    var revision: UInt64 = 0
    var threads: [UUID: (revision: UInt64, value: ThreadUpdate)] = [:]

    mutating func put(_ update: ThreadUpdate) {
        revision += 1
        threads[update.id] = (revision, update)
    }
}

enum UpdateSignal: Sendable { case ready, changed, disconnected }

struct UpdateState: Sendable {
    enum Phase { case connecting, online, readFailed, reconnecting, closed }

    enum Action {
        case open
        case signal(Int, UpdateSignal)
        case read(Int, WorkspaceSnapshot?)
        case retry(Int)
        case close
    }

    enum Effect {
        case subscribe(Int)
        case read(Int)
        case retry(Int)
        case cancel(Int)
        case deliver
    }

    private(set) var phase: Phase = .connecting
    private(set) var snapshot: WorkspaceSnapshot?
    private var next = 0
    private var subscription: Int?
    private var read: Int?
    private var retry: Int?
    private var dirty = false

    func active(_ id: Int) -> Bool {
        id == subscription || id == read || id == retry
    }

    /// A ready signal means the listener is installed. Every later invalidation
    /// while a read is outstanding costs at most one trailing read.
    mutating func reduce(_ action: Action) -> [Effect] {
        guard phase != .closed else { return [] }
        switch action {
        case .open:
            guard subscription == nil, retry == nil else { return [] }
            next += 1
            subscription = next
            return [.subscribe(next)]
        case .signal(let id, let signal):
            guard subscription == id else { return [] }
            switch signal {
            case .ready:
                guard phase == .connecting || phase == .reconnecting else { return [] }
                phase = .online
                return [.deliver, refresh()]
            case .changed:
                guard phase == .online || phase == .readFailed else { return [] }
                if read != nil {
                    dirty = true
                    return []
                }
                return [refresh()]
            case .disconnected:
                var effects = stop()
                phase = .reconnecting
                next += 1
                retry = next
                effects += [.deliver, .retry(next)]
                return effects
            }
        case .read(let id, let result):
            guard read == id else { return [] }
            read = nil
            var effects: [Effect] = []
            let previous = phase
            if let result {
                // A successful re-read also clears an error at the same revision.
                phase = .online
                if snapshot == nil || result.revision > (snapshot?.revision ?? 0) {
                    snapshot = result
                    effects.append(.deliver)
                }
            } else {
                phase = .readFailed
            }
            if effects.isEmpty && previous != phase { effects.append(.deliver) }
            if dirty { effects.append(refresh()) }
            return effects
        case .retry(let id):
            guard retry == id else { return [] }
            retry = nil
            return reduce(.open)
        case .close:
            phase = .closed
            return stop()
        }
    }

    private mutating func refresh() -> Effect {
        dirty = false
        next += 1
        read = next
        return .read(next)
    }

    private mutating func stop() -> [Effect] {
        let effects = [subscription, read, retry].compactMap { $0.map(Effect.cancel) }
        subscription = nil
        read = nil
        retry = nil
        dirty = false
        return effects
    }
}
