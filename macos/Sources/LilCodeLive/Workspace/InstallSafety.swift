import Foundation
import LilCodeSDK

/// Only an explicit install reply or a confirmed setup recovery may stop
/// the server. Ordinary quits use saveForQuit and leave it running.
@MainActor final class InstallSafety {
    private struct Stamp: Equatable {
        let revision: UInt64
        let scope: DraftScope
        let instance: String?
    }
    private var prepared: [UUID: Stamp]?
    private(set) var preparing = false
    var frozen: Bool { preparing || prepared != nil }

    private let pending = "Finish the active task or approval before continuing."
    private let unavailable = "Reconnect to the local server so Lil Code can check for active work."
    private let changed = "The windows or local server changed while saving drafts."
    private let writing = "Lil Code couldn’t verify every saved draft. Check local storage before continuing."

    private func stamps(_ windows: [LiveWindow]) -> [UUID: Stamp] {
        var result: [UUID: Stamp] = [:]
        for window in windows {
            result[window.id] = Stamp(
                revision: window.drafts.revision, scope: window.access.scope,
                instance: window.access.session.endpoint.instanceID)
        }
        return result
    }

    private func idle(_ rows: [LilCodeAPI.ThreadRecord]) -> Bool {
        rows.allSatisfy { row in
            switch row.knownStatus {
            case .completed, .failed, .interrupted, .cancelled: true
            case .running, .waiting, .stopping, nil: false
            }
        }
    }

    func canPause(_ windows: [LiveWindow]) -> String? {
        if windows.contains(where: { $0.surface.composing }) {
            return "Finish composing text before continuing."
        }
        if windows.contains(where: { $0.busy }) {
            return "Wait for the pending request or approval dialog to finish."
        }
        return nil
    }

    private func workBlocker(_ windows: [LiveWindow]) -> String? {
        if let reason = canPause(windows) { return reason }
        for window in windows {
            let snapshot = window.snapshot
            guard snapshot.phase == .ready, !snapshot.readFailed else { return unavailable }
            if !idle(snapshot.threads) || snapshot.transcripts.values.contains(where: { !$0.pending.isEmpty }) {
                return pending
            }
            let saved = window.drafts.value
            if saved.fresh.requestID != nil || saved.threads.values.contains(where: { $0.requestID != nil }) {
                return "Resolve the unconfirmed message before continuing."
            }
        }
        return nil
    }

    func saveForQuit(_ windows: [LiveWindow]) async -> String? {
        if let reason = canPause(windows) { return reason }
        let before = stamps(windows)
        do {
            for window in windows { try await window.drafts.flush() }
        } catch { return writing }
        guard stamps(windows) == before else { return changed }
        return canPause(windows)
    }

    /// Setup may have no connected windows. All open windows must belong
    /// to the exact helper the user agreed to stop. Keep their draft ledgers
    /// and selections mounted, and never trigger a connection from here.
    func stopForSetup(
        _ request: LocalService.SetupStop, service: LocalService, windows: [LiveWindow],
        unchanged: @MainActor () -> Bool
    ) async throws -> String? {
        guard !frozen, unchanged(),
            windows.allSatisfy({
                $0.access.session.endpoint.sameInstance(as: request.endpoint)
            })
        else { return changed }
        if let reason = workBlocker(windows) { return reason }
        let before = stamps(windows)
        preparing = true
        for window in windows { window.locked = true }
        defer {
            preparing = false
            for window in windows { window.locked = false }
        }
        if let reason = await saveForQuit(windows) { return reason }
        try Task.checkCancellation()
        guard unchanged(), before == stamps(windows) else { return changed }
        if let reason = workBlocker(windows) { return reason }
        try await service.stopForSetup(request)
        return nil
    }

    func prepare(
        windows: [LiveWindow], unchanged: @MainActor () -> Bool
    ) async -> String? {
        if prepared != nil { return blocker(windows: windows) }
        guard !preparing, !windows.isEmpty, unchanged() else { return unavailable }
        if let reason = workBlocker(windows) { return reason }
        let before = stamps(windows)
        guard before.count == windows.count else { return changed }
        preparing = true
        for window in windows { window.locked = true }
        defer {
            preparing = false
            if prepared == nil { for window in windows { window.locked = false } }
        }
        if let reason = await saveForQuit(windows) { return reason }

        // One managed profile on this Mac. Different projects can share the
        // same process. Each has its own authorization, checked independently.
        var managed: WorkspaceAccess?
        var seen = Set<DraftScope>()
        do {
            for window in windows {
                let access = window.access
                if let id = access.session.endpoint.instanceID {
                    if let previous = managed {
                        guard previous.session.endpoint.instanceID == id,
                            previous.scope.deviceID == access.scope.deviceID,
                            previous.session.endpoint.url == access.session.endpoint.url
                        else { return changed }
                    }
                    managed = access
                }
                guard seen.insert(access.scope).inserted else { continue }
                try await access.recheck()
                let threads = try await access.api.listThreads(
                    projectID: access.scope.projectID, includeArchived: true)
                guard idle(threads) else { return pending }
            }
            try Task.checkCancellation()
            guard unchanged(), stamps(windows) == before else { return changed }
            if let reason = workBlocker(windows) { return reason }
            if let managed, let instance = managed.session.endpoint.instanceID {
                // Rust atomically rejects new work, other grants' running
                // turns, pending approvals and live terminals at admission.
                try await managed.service.stop(instanceID: instance)
            }
        } catch ServiceFailure.busy {
            return "Finish active tasks, approvals and server terminals before continuing."
        } catch ServiceFailure.denied {
            return "Lil Code cannot verify that it started this server. Leave it running and reconnect."
        } catch ServiceFailure.changed {
            return changed
        } catch { return unavailable }

        guard unchanged(), before == stamps(windows), !Task.isCancelled else { return changed }
        prepared = before
        return blocker(windows: windows)
    }

    /// A disconnect following our confirmed atomic stop is expected. An
    /// external server must remain observable and is never stopped by this app.
    func blocker(windows: [LiveWindow]) -> String? {
        guard let prepared, prepared == stamps(windows), prepared.count == windows.count else { return changed }
        if let reason = canPause(windows) { return reason }
        for window in windows {
            guard window.locked, !window.drafts.problem else { return writing }
            if window.access.session.endpoint.instanceID == nil, let reason = workBlocker([window]) {
                return reason
            }
            if !idle(window.snapshot.threads) { return pending }
        }
        return nil
    }

    func resume(_ windows: [LiveWindow]) {
        prepared = nil
        for window in windows { window.locked = false }
    }
}
