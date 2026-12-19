import AppKit
import LilCodeClient

extension LiveApplication {
    func open(_ access: WorkspaceAccess, restoring saved: [SavedWindow]) throws {
        guard !quitting, !safety.frozen else { throw ServiceFailure.busy }
        if let existing = windows.values.first(where: { $0.access.scope == access.scope }) {
            try replace(access)
            if presentWindows { existing.surface.window.makeKeyAndOrderFront(nil) }
            return
        }
        let restored = saved.isEmpty ? [fresh(access)] : saved
        guard Set(restored.map(\.id)).count == restored.count,
            restored.allSatisfy({ windows[$0.id] == nil })
        else { throw DraftStore.Failure.corrupt }
        let feed = access.feed()
        var previous: LiveWindow?
        for item in restored {
            previous = mount(access, feed: feed, saved: item, after: previous)
        }
    }

    private func fresh(_ access: WorkspaceAccess) -> SavedWindow {
        SavedWindow(fresh: .init(access: access.subscription ? .read : .edit, baseBranch: "HEAD"))
    }

    @discardableResult
    private func mount(
        _ access: WorkspaceAccess, feed: WorkspaceFeed, saved: SavedWindow, after previous: LiveWindow?
    ) -> LiveWindow {
        let window = LiveWindow(
            access: access, feed: feed, store: store, saved: saved,
            defaults: presentWindows ? .standard : nil, updates: updates)
        windows[window.id] = window
        window.newWindow = { [weak self, weak window] in
            guard let self, let window, windows[window.id] === window, !quitting, !safety.frozen,
                !closing.contains(window.id)
            else { return }
            mount(window.access, feed: window.feed, saved: fresh(window.access), after: window)
        }
        window.reconnect = { [weak self, weak window] in
            guard let self, let window else { return }
            reconnect(window.access)
        }
        window.setup = { [weak self] in self?.presentSetup(restoring: false) }
        window.surface.requestClose = { [weak self, weak window] in
            guard let self, let window else { return true }
            return requestClose(window)
        }
        window.surface.didClose = { [weak self, weak window] in
            guard let self, let window else { return }
            didClose(window)
        }
        if presentWindows {
            let point = previous.map {
                let frame = $0.surface.window.frame
                return NSPoint(x: frame.minX + 20, y: frame.maxY - 20)
            }
            window.surface.show(cascadeFrom: point)
        }
        return window
    }

    private func requestClose(_ window: LiveWindow) -> Bool {
        guard !quitting, !closing.contains(window.id) else { return false }
        if windows.count == 1, panel == nil {
            guard updates?.canTerminate() != false else { return false }
            // Preserve the last window until the application has accepted quit.
            if presentWindows {
                NSApp.terminate(nil)
                return false
            }
        }
        guard !safety.frozen else { return false }
        if let reason = safety.canPause([window]) {
            report(reason)
            return false
        }
        closing.insert(window.id)
        window.locked = true
        Task { [self, window] in
            let reason = await safety.saveForQuit([window])
            closing.remove(window.id)
            if let reason {
                window.locked = false
                report(reason)
                return
            }
            window.surface.window.close()
        }
        return false
    }

    private func didClose(_ window: LiveWindow) {
        guard windows.removeValue(forKey: window.id) === window else { return }
        window.disconnect()
        let scope = window.access.scope
        if !windows.values.contains(where: { $0.access.scope == scope }) {
            reconnecting.removeValue(forKey: scope)?.cancel()
            Task { [feed = window.feed] in await feed.close() }
        }
        if windows.isEmpty, presentWindows { NSApp.mainMenu = setupMenus() }
    }

    func reconnect(_ access: WorkspaceAccess) {
        let scope = access.scope
        guard reconnecting[scope] == nil, !quitting, !safety.frozen,
            windows.values.contains(where: { $0.access.scope == scope })
        else { return }
        reconnecting[scope] = Task { [weak self] in
            defer {
                if !Task.isCancelled { self?.reconnecting[scope] = nil }
            }
            do {
                let session = try await access.service.session(
                    projectID: scope.projectID, accountID: scope.accountID, scopes: Array(access.grant.scopes))
                let next = try await WorkspaceAccess.open(
                    service: access.service, session: session, projectID: scope.projectID,
                    accountID: scope.accountID, agent: access.agent, project: access.project,
                    account: access.account, subscription: access.subscription)
                try Task.checkCancellation()
                guard let self, !quitting else { return }
                guard next.scope == scope else { throw ServiceFailure.changed }
                try replace(next)
            } catch {
                if let self, !Task.isCancelled, !quitting { report(Self.reason(for: error)) }
            }
        }
    }

    private func replace(_ next: WorkspaceAccess) throws {
        let group = windows.values.filter { $0.access.scope == next.scope }
        guard let head = group.first, !quitting, !safety.frozen,
            group.allSatisfy({
                !$0.busy && !$0.locked && $0.access.agent == next.agent
                    && $0.access.subscription == next.subscription && $0.feed === head.feed
            })
        else { throw ServiceFailure.busy }
        let old = head.feed
        let feed = next.feed()
        let retiring = Task { await old.close() }
        for window in group {
            try window.attach(next, feed: feed, after: retiring)
        }
    }
}
