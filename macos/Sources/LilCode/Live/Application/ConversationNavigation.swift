import Foundation
import LilCodeClient
import LilCodeSDK

extension LiveApplication {
    /// Publish selection synchronously. Only this particular read is
    /// superseded by another click, never the window or an in-flight turn.
    func openConversation(_ id: String, in window: LiveWindow) {
        guard !quitting, !safety.frozen, windows[window.id] === window, !closing.contains(window.id),
            !window.locked, !window.reviewOpen, !window.surface.composing,
            let target = ConversationTarget(id, in: catalog),
            let directory = catalog.directory, let reader = sidebarReader, reader.matches(directory),
            let service
        else { return }
        let page = window.browse(target)
        guard target.resumable else {
            window.browser.read(page, using: reader)
            return
        }
        window.browser.task = Task { [weak self, weak window, setup, store] in
            do {
                let workspace = try await setup.resume(target, using: service)
                let access = try await WorkspaceAccess.connect(workspace, service: service)
                async let verify = access.authorizeSelection(target)
                guard let window else { return }
                await window.finishRequest()
                try Task.checkCancellation()
                guard window.browser.selection === page, !window.busy else { throw ServiceFailure.busy }
                let original = window.drafts
                try await original.flush()
                let saved = try await store.load(access.scope)
                let row = try await verify
                try Task.checkCancellation()
                guard let self, windows[window.id] === window, window.browser.selection === page,
                    window.drafts === original, self.service === service, target.valid(in: catalog),
                    !window.locked, !window.busy, !quitting, !safety.frozen, !closing.contains(window.id)
                else { throw ServiceFailure.changed }
                indexDrafts(saved, in: access.scope)
                var next = saved.first { $0.id == window.id } ?? SavedWindow(id: window.id)
                next.selected = target.id
                let previous = window.feed
                let feed = windows.values.first { $0.access.scope == access.scope }?.feed ?? access.feed()
                try window.switchWorkspace(access, feed: feed, saved: next, store: store, initialRow: row)
                if !windows.values.contains(where: { $0.feed === previous }) { await previous.close() }
            } catch { window?.browser.fail(page, error) }
        }
    }

    func openConversation(_ id: String, in draft: FirstDraft) {
        guard let reader = sidebarReader, let service, let directory = catalog.directory,
            reader.matches(directory), let target = ConversationTarget(id, in: catalog),
            !draft.surface.composing, draft.pending == nil, !draft.choosingProject
        else { return }
        let page = draft.browser.begin(target)
        // An unbound prompt must never attach to a provider just because
        // the user opened a conversation. New Thread brings it back intact.
        guard target.resumable, !draft.hasInput else {
            draft.browser.read(page, using: reader)
            return
        }
        draft.browser.task = Task { [weak self, weak draft, setup, store] in
            do {
                let workspace = try await setup.resume(target, using: service)
                let access = try await WorkspaceAccess.connect(workspace, service: service)
                async let verify = access.authorizeSelection(target)
                let saved = try await store.load(access.scope)
                let row = try await verify
                try Task.checkCancellation()
                guard let self, let draft, draft.browser.selection === page,
                    draftWindows[draft.id] === draft, target.valid(in: catalog),
                    self.service === service, !draft.hasInput, !quitting, !safety.frozen
                else { throw ServiceFailure.changed }
                draft.project = target.project
                draft.projectBinding = target.binding
                try open(
                    access, restoring: saved, initial: draft, thread: target.id,
                    primaryEditorID: workspace.primaryEditorID, initialRow: row)
                draft.browser.cancel(clear: true)
            } catch { draft?.browser.fail(page, error) }
        }
    }
}
