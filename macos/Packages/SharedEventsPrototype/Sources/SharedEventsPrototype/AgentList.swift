/// Stable, non-secret identities. A replacement grant gets its own identity,
/// even when the account and server are unchanged.
struct StreamScope: Hashable, Sendable {
    let serverID: String
    let accountID: String
    let grantID: String
}

struct Agent: Equatable, Identifiable, Sendable {
    let id: String
    let name: String
    let running: Bool
}

/// A complete list with a monotonically increasing revision within one scope.
struct Snapshot: Equatable, Sendable {
    let revision: UInt64
    let agents: [Agent]
}

struct FeedState: Equatable, Sendable {
    enum Phase { case connecting, online, reconnecting, readFailed }
    var phase: Phase = .connecting
    var snapshot: Snapshot?
}

struct AgentListState: Equatable, Sendable {
    private(set) var feed = FeedState()
    private(set) var selectedID: Agent.ID?
    var agents: [Agent] { feed.snapshot?.agents ?? [] }

    enum Action {
        case update(FeedState)
        case select(Agent.ID)
    }

    mutating func reduce(_ action: Action) {
        switch action {
        case .update(let state):
            feed = state
            if let selectedID, !agents.contains(where: { $0.id == selectedID }) {
                self.selectedID = nil
            }
        case .select(let id):
            if agents.contains(where: { $0.id == id }) { selectedID = id }
        }
    }
}

/// A window owns its selection. Native focus and scroll position stay in the view.
@MainActor final class AgentWindow {
    private(set) var state = AgentListState()
    private var render: ((AgentListState) -> Void)?
    var onClose: (() -> Void)?

    init(render: @escaping (AgentListState) -> Void) {
        self.render = render
    }

    func show(_ feed: FeedState) {
        state.reduce(.update(feed))
        render?(state)
    }

    func send(_ action: AgentListState.Action) {
        guard let render else { return }
        let previous = state
        state.reduce(action)
        if previous != state { render(state) }
    }

    func close() {
        render = nil
        let detach = onClose
        onClose = nil
        detach?()
    }
}
