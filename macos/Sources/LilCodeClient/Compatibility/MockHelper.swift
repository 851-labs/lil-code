import Foundation

/// A profile can be occupied even when the app cannot identify a server.
/// Only a confirmed vacancy permits a simulated start.
enum HelperDiscovery: Equatable, Sendable {
    case vacant, starting, stale, occupied, unavailable
    case ready(ServerReport)
}

enum HelperFailure: Error, Equatable {
    case unresolved, incompatible, denied, changed, busy
}

protocol HelperClient: Sendable {
    func discover() async -> HelperDiscovery
    func ensure() async throws -> ServerReport
    func stop(instance: UUID) async throws
}

extension HelperClient {
    /// Only an explicit update request reaches this path. If a different
    /// service took over, do not replace it or replay the request against it.
    func update(instance: UUID) async throws -> ServerReport {
        guard case .ready(let current) = await discover() else { throw HelperFailure.unresolved }
        guard current.managedInstance == instance, current.updateAvailable else { throw HelperFailure.changed }
        try Task.checkCancellation()
        try await stop(instance: instance)
        return try await ensure()
    }
}

/// One in-memory profile, shared by its callers. No process, files or credentials.
actor MockHelper: HelperClient {
    private var state: HelperDiscovery
    private var savedProfile: ServerReport?

    init(_ state: HelperDiscovery) { self.state = state }

    func discover() -> HelperDiscovery { state }

    func ensure() throws -> ServerReport {
        try Task.checkCancellation()
        switch state {
        case .vacant:
            // Changing the mock instance cannot add permissions to an existing profile.
            var report = savedProfile ?? ServerReport()
            savedProfile = nil
            report.managedInstance = UUID()
            report.updateAvailable = false
            state = .ready(report)
            return report
        case .ready(let report):
            try validate(report)
            return report
        case .starting, .stale, .occupied, .unavailable:
            throw HelperFailure.unresolved
        }
    }

    func stop(instance: UUID) throws {
        try Task.checkCancellation()
        guard case .ready(let report) = state else { throw HelperFailure.unresolved }
        // These checks and the transition share one actor turn. A prior
        // discovery result cannot authorize a later stop by itself.
        try validate(report)
        guard let owned = report.managedInstance else { throw HelperFailure.denied }
        guard owned == instance else { throw HelperFailure.changed }
        guard report.idle else { throw HelperFailure.busy }
        savedProfile = report
        state = .vacant
    }

    private func validate(_ report: ServerReport) throws {
        guard report.host == .mac, report.connection == .ready else { throw HelperFailure.denied }
        guard report.compatible else { throw HelperFailure.incompatible }
        guard report.canRead else { throw HelperFailure.denied }
    }

    func answer(_ id: UUID, revoked: Bool) throws -> ServerReport {
        try Task.checkCancellation()
        guard case .ready(var report) = state else { throw HelperFailure.unresolved }
        guard report.approval?.id == id else { throw HelperFailure.changed }
        guard report.canDecide else { throw HelperFailure.denied }
        if revoked {
            report.connection = .denied
            report.grants = nil
            report.managedInstance = nil
            state = .ready(report)
            throw HelperFailure.denied
        }
        report.approval = nil
        state = .ready(report)
        return report
    }
}
