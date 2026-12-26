import Foundation
import MisoClient
import MisoSDK

/// One serial queue per profile, shared by all its windows. Keep the last
/// authorized snapshot separate from the edits still waiting for a reply.
@MainActor final class SidebarChanges {
    struct Request {
        let id = UUID()
        let window: UUID
        var edit: SidebarEdit
    }

    private(set) var pending: [Request] = []
    private(set) var base: WorkspaceCatalog?
    private var receivedAt: ContinuousClock.Instant?
    var task: Task<Void, Never>?

    func clear() {
        task?.cancel()
        task = nil
        pending = []
        base = nil
        receivedAt = .now
    }

    func receive(_ next: WorkspaceCatalog, readAt: ContinuousClock.Instant) -> WorkspaceCatalog? {
        guard let directory = next.directory else {
            clear()
            return next
        }
        guard receivedAt.map({ readAt >= $0 }) ?? true else { return nil }
        if let previous = base?.directory,
            previous.readerID != directory.readerID || previous.deviceID != directory.deviceID
        {
            clear()
        }
        receivedAt = readAt
        guard !pending.isEmpty else { return next }
        base = next
        return projection()
    }

    func enqueue(_ request: Request, in current: WorkspaceCatalog) -> WorkspaceCatalog? {
        var next = current
        guard next.directory?.apply(request.edit) == true else { return nil }
        if pending.isEmpty { base = current }
        pending.append(request)
        return next
    }

    func finish(
        _ request: Request, result: Result<String?, Error>, refresh: WorkspaceCatalog?,
        readAt: ContinuousClock.Instant
    ) -> WorkspaceCatalog? {
        guard pending.first?.id == request.id else { return nil }
        pending.removeFirst()
        if case .success(let id) = result {
            var edit = request.edit
            if case .create(let temporary, let name) = request.edit, let id {
                edit = .create(id: id, name: name)
                for index in pending.indices {
                    pending[index].edit = pending[index].edit.resolving(temporary, to: id)
                }
            }
            base?.directory?.apply(edit)
        }
        // A write reply cannot supersede a stream group still being projected.
        if let refresh, receivedAt.map({ readAt >= $0 }) ?? true {
            receivedAt = readAt
            base = refresh
        }
        let next = projection()
        if pending.isEmpty { base = nil }
        return next
    }

    private func projection() -> WorkspaceCatalog? {
        guard var next = base else { return nil }
        for change in pending {
            // A read can see a newly created section before the write reply.
            // Keep the provisional row until we know the ID. The authoritative
            // snapshot stays intact in case a different client won the name.
            if case .create(_, let name) = change.edit {
                next.directory?.sections.removeAll {
                    $0.name.localizedCaseInsensitiveCompare(name) == .orderedSame
                }
            }
            next.directory?.apply(change.edit)
        }
        return next
    }
}

extension LiveApplication {
    func organize(_ edit: SidebarEdit, in window: UUID) {
        guard !quitting, !safety.frozen, !closing.contains(window), let service,
            let reader = sidebarReader, let directory = catalog.directory, reader.matches(directory),
            let projected = sidebarChanges.enqueue(.init(window: window, edit: edit), in: catalog)
        else {
            surface(window)?.showSidebarNotice("Couldn’t apply this change. Check the sidebar and try again.")
            return
        }
        publishCatalog(projected)
        guard sidebarChanges.task == nil else { return }
        sidebarChanges.task = Task { [weak self] in
            await self?.saveSidebar(using: service, reader: reader)
        }
    }

    private func saveSidebar(using service: LocalService, reader: SidebarReader) async {
        defer { if !Task.isCancelled { sidebarChanges.task = nil } }
        var organizer: MisoAPI?
        while let request = sidebarChanges.pending.first, !Task.isCancelled, self.service === service {
            let result: Result<String?, Error>
            do {
                guard var current = sidebarChanges.base?.directory, reader.matches(current),
                    current.apply(request.edit)
                else { throw ServiceFailure.changed }
                if organizer == nil { organizer = try await reader.organizer(using: service) }
                guard let organizer else { throw ServiceFailure.denied }
                try Task.checkCancellation()
                result = .success(try await organizer.write(request.edit, requestID: request.id.uuidString))
            } catch {
                result = .failure(error)
            }

            // The shared stream confirms successful edits. Recover conflicts
            // explicitly, and refresh a standalone reader after its last edit.
            var refresh: WorkspaceCatalog?
            let readAt = ContinuousClock.now
            let failed: Bool
            if case .failure = result { failed = true } else { failed = false }
            if failed || (sidebarUpdates == nil && sidebarChanges.pending.count == 1) {
                do {
                    refresh = try await reader.read(setup)
                } catch {
                    guard !Task.isCancelled, self.service === service else { return }
                    switch error {
                    case MisoAPI.Failure.server(401, _, _), MisoAPI.Failure.server(403, _, _),
                        ServiceFailure.denied, ServiceFailure.changed, is LocalSetupError:
                        sidebarUpdates?.cancel()
                        sidebarReader = nil
                        updateCatalog(.init(deviceID: catalog.deviceID))
                        return
                    default: break
                    }
                }
            }
            guard !Task.isCancelled, self.service === service,
                let projected = sidebarChanges.finish(request, result: result, refresh: refresh, readAt: readAt)
            else { return }
            if case .create(let temporary, _) = request.edit, case .success(let id?) = result {
                for window in windows.values { window.surface.confirmSection(temporary, as: id) }
                for draft in draftWindows.values { draft.surface.confirmSection(temporary, as: id) }
            }
            if projected != catalog { publishCatalog(projected) }
            if failed {
                surface(request.window)?.showSidebarNotice(
                    "Couldn’t save this change. Check the sidebar and try again.")
            }
        }
    }
}

extension MisoAPI {
    fileprivate func write(_ edit: SidebarEdit, requestID: String) async throws -> String? {
        let change: SidebarChange
        switch edit {
        case .create(_, let name):
            return try await prepareSectionCreate(requestID: requestID, name: name).sendSidebarEdit()
        case .rename(let section, let name): change = .rename(section, name: name)
        case .remove(let section): change = .delete(section)
        case .reorder(let section, let before): change = .move(section, before: before)
        case .group(let grouping):
            switch grouping {
            case .none: change = .group(.none)
            case .host: change = .group(.host)
            case .project: change = .group(.project)
            }
        case .title(let id, let title): change = .thread(id, .title(title))
        case .pin(let id, let value): change = .thread(id, .pin(value))
        case .archive(let id, let value): change = .thread(id, .archive(value))
        case .place(let id, let destination, let before):
            switch destination {
            case .pinned: change = .thread(id, .place(.pinned(before: before)))
            case .section(let section): change = .thread(id, .place(.section(section, before: before)))
            case .ungrouped: change = .thread(id, .place(.ungrouped))
            }
        }
        try await prepareSidebarChange(requestID: requestID, change).sendSidebarEdit()
        return nil
    }
}

extension MisoAPI.PreparedMutation {
    fileprivate func sendSidebarEdit() async throws -> Output {
        do {
            return try await send()
        } catch MisoAPI.Failure.transport {
            try Task.checkCancellation()
            return try await send()
        }
    }
}
