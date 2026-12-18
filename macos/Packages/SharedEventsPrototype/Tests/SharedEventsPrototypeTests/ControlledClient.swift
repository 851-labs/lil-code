@testable import SharedEventsPrototype

/// Keep cancelled callbacks so tests can deliberately deliver them late.
@MainActor final class Pending<Value> {
    let scope: StreamScope?
    let deliver: @MainActor (Value) -> Void
    private(set) var cancellations = 0
    var onCancel: Cancel?
    var active: Bool { cancellations == 0 }

    init(_ scope: StreamScope?, _ deliver: @escaping @MainActor (Value) -> Void) {
        self.scope = scope
        self.deliver = deliver
    }

    func cancel() {
        cancellations += 1
        onCancel?()
    }
}

@MainActor final class ControlledClient: EventClient {
    private(set) var streams: [Pending<StreamSignal>] = []
    private(set) var reads: [Pending<Snapshot?>] = []
    private(set) var retries: [Pending<Void>] = []
    private(set) var peakReads = 0

    func makeHub() -> SharedEvents {
        SharedEvents(client: self) { fire in
            let pending = Pending<Void>(nil) { _ in fire() }
            self.retries.append(pending)
            return pending.cancel
        }
    }

    func subscribe(_ scope: StreamScope, receive: @escaping @MainActor (StreamSignal) -> Void) -> Cancel {
        let pending = Pending(scope, receive)
        streams.append(pending)
        return pending.cancel
    }

    func read(_ scope: StreamScope, completion: @escaping @MainActor (Snapshot?) -> Void) -> Cancel {
        let pending = Pending(scope, completion)
        reads.append(pending)
        peakReads = max(peakReads, reads.filter { $0.scope == scope && $0.active }.count)
        return pending.cancel
    }
}

let sampleScope = StreamScope(serverID: "local", accountID: "first", grantID: "alpha")

func sampleAgents(_ count: Int, running: Bool = false) -> [Agent] {
    (0..<count).map { Agent(id: String($0), name: "Agent \($0)", running: running) }
}
