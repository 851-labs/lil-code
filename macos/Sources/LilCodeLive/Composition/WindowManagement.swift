import AppKit
import LilCodeClient
import LilCodeSDK

extension LiveApplication {
    /// Relaunch adopts one editor. A fresh window never consumes another
    /// window's archive, even when the current account has no Chats history.
    func open(
        _ access: WorkspaceAccess, restoring saved: [SavedWindow], initial: FirstDraft? = nil,
        thread: String? = nil, primaryEditorID: UUID? = nil, initialRow: LilCodeAPI.ThreadRecord? = nil
    ) throws {
        guard !quitting, !safety.frozen else { throw ServiceFailure.busy }
        indexDrafts(saved, in: access.scope)
        var item: SavedWindow
        if let initial {
            guard draftWindows[initial.id] === initial, initial.project?.id == access.scope.projectID,
                initial.projectBinding == access.scope.projectBinding
            else { throw ServiceFailure.changed }
            let preferred = initial.isPrimary ? primaryEditorID ?? initial.id : initial.id
            guard windows[preferred] == nil, preferred == initial.id || draftWindows[preferred] == nil
            else { throw ServiceFailure.busy }
            item = saved.first { $0.id == preferred } ?? SavedWindow(id: preferred)
            if initial.hasInput {
                guard item.fresh == SavedDraft() else { throw ServiceFailure.changed }
                item.selected = nil
                item.fresh = SavedDraft(initial.input)
            }
            draftWindows[initial.id] = nil
            repairs[initial.id] = nil
        } else {
            item = saved.first { windows[$0.id] == nil && draftWindows[$0.id] == nil } ?? SavedWindow()
        }
        if let thread { item.selected = thread }
        let feed = windows.values.first { $0.access.scope == access.scope }?.feed ?? access.feed()
        let window = mount(access, feed: feed, saved: item, after: nil, initial: initial, initialRow: initialRow)
        if initial != nil { window.surface.focus() }
    }

    @discardableResult
    private func mount(
        _ access: WorkspaceAccess, feed: WorkspaceFeed, saved: SavedWindow, after previous: LiveWindow?,
        initial: FirstDraft? = nil, initialRow: LilCodeAPI.ThreadRecord? = nil
    ) -> LiveWindow {
        let window = LiveWindow(
            access: access, feed: feed, store: store, saved: saved,
            preferences: displayPreferences, updates: updates, initial: initial?.surface,
            freshIdentity: initial?.freshIdentity ?? UUID(), isPrimary: initial?.isPrimary ?? (previous == nil),
            initialRow: initialRow)
        windows[window.id] = window
        window.organize = { [weak self, weak window] edit in
            guard let self, let window, windows[window.id] === window else { return }
            organize(edit, in: window.id)
        }
        window.navigate = { [weak self, weak window] destination in
            guard let self, let window else { return }
            navigate(destination, in: window)
        }
        window.openConversation = { [weak self, weak window] id in
            guard let self, let window else { return }
            openConversation(id, in: window)
        }
        window.olderPage = { [weak self, weak window] page in
            guard let reader = self?.sidebarReader else { return }
            window?.browser.read(page, using: reader, older: true)
        }
        window.newWindow = { [weak self, weak window] in
            guard let self, let window, windows[window.id] === window, !quitting, !safety.frozen,
                !closing.contains(window.id)
            else { return }
            mount(window.access, feed: window.feed, saved: SavedWindow(), after: window)
        }
        window.surface.canReopenDraft = { [weak self, weak window] in
            guard let self, let window, !window.locked, switching[window.id] == nil else { return false }
            return savedEditors[window.access.scope]?.contains { surface($0) == nil } == true
        }
        window.reopenDraft = { [weak self, weak window] in
            guard let self, let window else { return }
            reopenDraft(after: window)
        }
        updateSidebar(in: window)
        if initial != nil && window.surface.canReopenDraft() { window.showSavedDraft() }
        window.reconnect = { [weak self, weak window] in
            guard let self, let window else { return }
            reconnect(window.access)
        }
        window.setup = { [weak self, id = window.id] in self?.showAccounts(in: id) }
        window.chooseHarness = { [weak self, id = window.id] in self?.chooseHarness($0, in: id) }
        window.recoverAccount = { [weak self, id = window.id] _ in self?.recoverAccount(in: id) }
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
            if let initial {
                initial.surface.focus()
            } else {
                window.surface.show(cascadeFrom: point)
            }
        }
        return window
    }

    func indexDrafts(_ saved: [SavedWindow], in scope: DraftScope) {
        savedEditors[scope] = Set(saved.compactMap { $0.reopeningDraft?.id })
    }

    /// This explicit menu command can recover only a closed editor from the
    /// current account, exact project binding and verified local grant.
    private func reopenDraft(after window: LiveWindow) {
        let id = window.id
        guard !quitting, !safety.frozen, windows[id] === window, window.surface.canReopenDraft() else { return }
        let access = window.access
        switching[id] = Task { [self] in
            defer {
                switching[id] = nil
                window.clearSavedDraftNotice()
            }
            do {
                let saved = try await store.load(access.scope)
                indexDrafts(saved, in: access.scope)
                guard
                    let candidate = saved.last(where: { surface($0.id) == nil && $0.reopeningDraft != nil })?
                        .reopeningDraft
                else { return }
                try await access.recheck(checkProject: true)
                if let thread = candidate.selected { try await access.verifyConversation(thread) }
                try Task.checkCancellation()
                guard !quitting, !safety.frozen, windows[id] === window, window.access.scope == access.scope,
                    surface(candidate.id) == nil, !closing.contains(id)
                else { return }
                mount(window.access, feed: window.feed, saved: candidate, after: window)
            } catch {
                if !Task.isCancelled && !quitting { report(Self.reason(for: error)) }
            }
        }
    }

    private func requestClose(_ window: LiveWindow) -> Bool {
        guard !quitting, !window.locked, !closing.contains(window.id) else { return false }
        if windows.count == 1, draftWindows.isEmpty, panel == nil {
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
        if setupWindowID == window.id { dismissSetup() }
        switching.removeValue(forKey: window.id)?.cancel()
        repairs[window.id] = nil
        signingIn.removeValue(forKey: window.id)?.cancel()
        window.disconnect()
        let scope = window.access.scope
        if window.drafts.value.reopeningDraft != nil {
            savedEditors[scope, default: []].insert(window.id)
        } else {
            savedEditors[scope]?.remove(window.id)
        }
        if !windows.values.contains(where: { $0.access.scope == scope }) {
            reconnecting.removeValue(forKey: scope)?.cancel()
            Task { [feed = window.feed] in await feed.close() }
        }
        if windows.isEmpty, draftWindows.isEmpty, presentWindows { NSApp.mainMenu = setupMenus() }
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
                    account: access.account, isSubscription: access.isSubscription, projectURL: access.projectURL,
                    verifiedProject: access.verifiedProject, initialModel: access.initialModel)
                try Task.checkCancellation()
                guard let self, !quitting else { return }
                guard next.scope == scope else { throw ServiceFailure.changed }
                try replace(next)
                observeSidebar(using: next.service)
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
                    && $0.access.isSubscription == next.isSubscription && $0.feed === head.feed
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
