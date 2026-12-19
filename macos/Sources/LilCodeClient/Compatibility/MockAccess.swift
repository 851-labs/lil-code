import Foundation

enum AccessSample: String, CaseIterable {
    case current = "Current server"
    case older = "Older server"
    case newer = "Newer server"
    case incompatible = "Incompatible API"
    case missingAccess = "Unknown access"
    case unfamiliarGrant = "Unknown grant"
    case denied = "Access denied"
    case offline = "Offline peer"
    case update = "Update available"
    case busy = "Work in progress"
    case approval = "Pending approval"
    case revoked = "Access changed"

    var report: ServerReport {
        var value = ServerReport()
        switch self {
        case .current: break
        case .older:
            value.host = .mini
            value.methods.remove("turn.steer")
            value.capabilities.remove("turnSteer")
            value.startFields.remove("attachmentIds")
        case .newer:
            value.methods.insert("sample.futureMethod")
            value.capabilities.insert("futureFeature")
            value.work = .unknown("futureState")
        case .incompatible:
            value.api = 2
        case .missingAccess:
            value.methods.remove("client.current")
            value.verifiedRead = true
        case .unfamiliarGrant:
            value.grants = ["read", "futureGrant"]
        case .denied:
            value.connection = .denied
        case .offline:
            value.host = .mini
            value.connection = .offline
        case .update, .busy:
            value.updateAvailable = true
            if self == .busy { value.work = .running }
        case .approval, .revoked:
            value.approval = Approval(action: "Update SidebarTests.swift", folder: "Sample project")
            value.updateAvailable = true
        }
        return value
    }
}

struct AccessClient: Sendable {
    var run: @Sendable (AccessState.Request, ServerReport) async throws -> ServerReport

    static func sample(revokeOnDecision: Bool = false) -> Self {
        Self { request, current in
            try await Task.sleep(for: .milliseconds(250))
            var next = current
            switch request {
            case .check:
                next.connection = .ready
            case .decide:
                if revokeOnDecision {
                    next.connection = .denied
                    next.grants = nil
                } else {
                    next.approval = nil
                }
            }
            return next
        }
    }
}

/// Owns only the cancellable sample effect. The AppKit surface has no client.
@MainActor final class AccessSession {
    private let client: AccessClient
    private var task: Task<Void, Never>?
    private(set) var state: AccessState
    var render: (AccessState) -> Void = { _ in }

    init(_ report: ServerReport, client: AccessClient = .sample()) {
        state = AccessState(report)
        self.client = client
    }

    deinit { task?.cancel() }

    func send(_ action: AccessState.Action) {
        let previous = state
        let effect = state.reduce(action)
        if previous != state { render(state) }
        switch effect {
        case .run(let generation, let request, let report):
            task?.cancel()
            task = Task { [weak self, client] in
                let next: ServerReport
                do {
                    next = try await client.run(request, report)
                } catch {
                    var failure = report
                    failure.connection = .offline
                    next = failure
                }
                guard !Task.isCancelled else { return }
                self?.send(.result(generation, next))
            }
        case .cancel:
            task?.cancel()
            task = nil
        case nil: break
        }
    }
}
