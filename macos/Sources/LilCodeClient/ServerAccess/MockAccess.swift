import Dependencies
import Foundation

package enum AccessSample: String, CaseIterable {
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
            value.managedInstance = UUID()
            value.updateAvailable = true
            if self == .busy { value.work = .running }
        case .approval, .revoked:
            value.managedInstance = UUID()
            value.approval = Approval(action: "Update SidebarTests.swift", folder: "Sample project")
            value.updateAvailable = true
        }
        return value
    }
}

struct AccessClient: Sendable {
    struct Refused: Error { let latest: ServerReport }

    var run: @Sendable (AccessState.Request, ServerReport) async throws -> ServerReport

    static func sample(_ initial: ServerReport, revokeOnDecision: Bool = false) -> Self {
        let helper = MockHelper(.ready(initial))
        @Dependency(\.continuousClock) var clock
        return Self { [clock] request, current in
            try await clock.sleep(for: .milliseconds(250))
            do {
                switch request {
                case .check:
                    if current.managedInstance != nil, case .ready(let latest) = await helper.discover() {
                        return latest
                    }
                    var next = current
                    next.connection = .ready
                    return next
                case .update(let id):
                    return try await helper.update(instance: id)
                case .decide(let id, _):
                    return try await helper.answer(id, revoked: revokeOnDecision)
                }
            } catch let failure as HelperFailure {
                // A second window may already have resolved this approval
                // or replaced the helper. Refresh without claiming success.
                guard case .ready(let latest) = await helper.discover() else { throw failure }
                throw Refused(latest: latest)
            }
        }
    }
}

/// Owns only the cancellable sample effect. The AppKit surface has no client.
@MainActor package final class AccessSession {
    private let client: AccessClient
    private var task: Task<Void, Never>?
    private(set) var state: AccessState
    var render: (AccessState) -> Void = { _ in }

    package convenience init(sample: AccessSample) {
        let report = sample.report
        self.init(report, client: .sample(report, revokeOnDecision: sample == .revoked))
    }

    package var hasApproval: Bool { state.report.approval != nil }
    package func cancel() { send(.cancel) }

    init(_ report: ServerReport, client: AccessClient? = nil) {
        state = AccessState(report)
        self.client = client ?? .sample(report)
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
                let result: AccessState.Action
                do {
                    result = .result(generation, try await client.run(request, report))
                } catch let refused as AccessClient.Refused {
                    result = .result(generation, refused.latest, confirmed: false)
                } catch {
                    var failure = report
                    failure.connection = .offline
                    result = .result(generation, failure, confirmed: false)
                }
                guard !Task.isCancelled else { return }
                self?.send(result)
            }
        case .cancel:
            task?.cancel()
            task = nil
        case nil: break
        }
    }
}
