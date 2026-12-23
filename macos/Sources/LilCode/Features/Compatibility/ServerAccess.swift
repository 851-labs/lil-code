import Foundation

/// A small, already-decoded sample of hello, method discovery and client access.
/// Unknown strings survive discovery but confer no rights.
struct ServerReport: Equatable, Sendable {
    enum Connection { case ready, denied, offline }
    enum Work: Equatable {
        case idle, running
        case unknown(String)
    }

    var host: Host = .mac
    var connection: Connection = .ready
    var api = 1
    var methods: Set<String> = [
        "client.current", "thread.list", "thread.read", "turn.start", "turn.steer", "approval.respond",
    ]
    var capabilities: Set<String> = ["turnSteer"]
    var grants: Set<String>? = ["read", "run", "approve"]
    var verifiedRead = false
    var startFields: Set<String> = ["threadId", "prompt", "requestId", "attachmentIds"]
    var work: Work = .idle
    var approval: Approval?
    var updateAvailable = false
    /// Supplied only for a verified local instance with separate management access.
    /// A conversation grant alone never populates this value.
    var managedInstance: UUID?

    var availableUpdate: UUID? {
        guard host == .mac, canRead, updateAvailable, idle else { return nil }
        return managedInstance
    }

    var compatible: Bool {
        connection == .ready && api == 1 && methods.isSuperset(of: ["thread.list", "thread.read"])
    }

    var access: Set<String>? { methods.contains("client.current") ? grants : nil }
    var canRead: Bool { compatible && (access?.contains("read") ?? verifiedRead) }

    func canSend(attachments: Bool) -> Bool {
        guard canRead, access?.contains("run") == true, methods.contains("turn.start"),
            startFields.isSuperset(of: ["threadId", "prompt", "requestId"])
        else { return false }
        if case .unknown = work { return false }
        return !attachments || startFields.contains("attachmentIds")
    }

    var canSteer: Bool {
        if case .unknown = work { return false }
        return canRead && access?.contains("run") == true && methods.contains("turn.steer")
            && capabilities.contains("turnSteer")
    }

    var canDecide: Bool {
        guard canRead, approval != nil, access?.contains("approve") == true,
            methods.contains("approval.respond")
        else { return false }
        if case .unknown = work { return false }
        return true
    }

    var idle: Bool { work == .idle && approval == nil }
}

struct AccessState: Equatable, Sendable {
    enum Request: Equatable, Sendable {
        case check
        case update(UUID)
        case decide(UUID, allow: Bool)
    }

    enum Action {
        case request(Request)
        case result(Int, ServerReport, confirmed: Bool = true)
        case replace(ServerReport)
        case cancel
    }

    enum Effect {
        case run(Int, Request, ServerReport)
        case cancel
    }

    private(set) var report: ServerReport
    private(set) var pending: Request?
    private(set) var receipt: String?
    private var generation = 0

    init(_ report: ServerReport) { self.report = report }

    mutating func reduce(_ action: Action) -> Effect? {
        switch action {
        case .request(let request):
            guard pending == nil else { return nil }
            if case .update(let id) = request, report.availableUpdate != id { return nil }
            if case .decide(let id, _) = request {
                guard report.canDecide, report.approval?.id == id else { return nil }
            }
            generation += 1
            pending = request
            receipt = nil
            return .run(generation, request, report)
        case .result(let id, let latest, let confirmed):
            guard id == generation, let request = pending, latest.host == report.host else { return nil }
            pending = nil
            report = latest
            guard confirmed else { return nil }
            if case .decide(_, let allow) = request, latest.compatible, latest.approval == nil {
                receipt = allow ? "Allowed once" : "Denied"
            } else if case .update(let old) = request, let replacement = latest.managedInstance,
                old != replacement, latest.canRead, !latest.updateAvailable
            {
                receipt = "Updated"
            } else if request == .check && latest.compatible {
                receipt = "Checked"
            }
            return nil
        case .replace(let latest):
            self.report = latest
            receipt = nil
            return reduce(.cancel)
        case .cancel:
            generation += 1
            pending = nil
            return .cancel
        }
    }
}
