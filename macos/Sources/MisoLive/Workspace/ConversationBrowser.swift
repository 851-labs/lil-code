import Foundation
import MisoClient
import MisoSDK

/// There is only one visible destination per physical window. Cancelling a
/// read does not cancel a running turn, affect another editor or change grants.
@MainActor final class ConversationBrowser {
    struct Cached {
        let target: ConversationTarget
        let transcript: FeedTranscript
        let draft: ConnectedState.Input?
        let authorization: UUID?
    }

    final class Selection {
        let target: ConversationTarget
        var cached: Cached?
        var notice: WindowNotice?
        var reading = true
        var following = false

        init(_ target: ConversationTarget, cached: Cached?) {
            self.target = target
            self.cached = cached
        }
    }

    private var cache: [Cached] = []
    private(set) var selection: Selection?
    var task: Task<Void, Never>?
    var changed: () -> Void = {}

    func remember(_ value: Cached) {
        cache.removeAll { $0.target.id == value.target.id }
        if cache.count >= 16 { cache.removeFirst() }
        cache.append(value)
    }

    func invalidate(_ catalog: WorkspaceCatalog) {
        cache.removeAll { !$0.target.valid(in: catalog) }
        if let selection, !selection.target.valid(in: catalog) { cancel() }
    }

    func cancel(clear: Bool = false) {
        task?.cancel()
        task = nil
        selection = nil
        if clear { cache.removeAll() }
    }

    func begin(_ target: ConversationTarget) -> Selection {
        let next = select(target)
        changed()
        return next
    }

    private func select(_ target: ConversationTarget) -> Selection {
        cancel()
        let prior = cache.last { $0.target.id == target.id && target.matches($0.transcript.thread) }
        let next = Selection(target, cached: prior)
        selection = next
        return next
    }

    /// The account feed omits archived threads. Keep the open page on its
    /// original conversation using the sidebar's read grant. Restoring a
    /// different account's page must never switch the underlying editor.
    func followArchive(in catalog: WorkspaceCatalog, using reader: SidebarReader?, editor: String? = nil) {
        guard let id = selection?.target.id ?? editor, let row = catalog.history[id],
            row.archived != (selection?.target.row.archived ?? false),
            row.archived || editor != id,
            let reader, let directory = catalog.directory, reader.matches(directory),
            let target = ConversationTarget(id, in: catalog)
        else { return }
        if let previous = selection?.target {
            guard previous.reader == target.reader, previous.device == target.device,
                previous.row.matches(row), previous.row.location == row.location,
                previous.binding == target.binding
            else { return }
        }
        // The caller renders the complete catalog immediately after this call.
        read(select(target), using: reader)
    }

    func fail(_ current: Selection, _ error: Error) {
        guard selection === current, !Task.isCancelled else { return }
        switch error {
        case ServiceFailure.denied, ServiceFailure.changed, LocalSetupError.accountChanged,
            LocalSetupError.trustRequired, MisoAPI.Failure.server(401, _, _),
            MisoAPI.Failure.server(403, _, _), MisoAPI.Failure.server(404, _, _):
            cache.removeAll { $0.target.id == current.target.id }
            current.cached = nil
            current.notice = WindowNotice("Conversation unavailable · Refresh", .refresh)
        default:
            current.notice = WindowNotice("Couldn’t load conversation · Retry", .refresh)
        }
        current.reading = false
        changed()
    }

    func read(_ current: Selection, using reader: SidebarReader, older: Bool = false) {
        guard selection === current else { return }
        let target = current.target
        let previous = current.cached?.transcript
        let cursor = older ? previous?.before : nil
        guard !older || (cursor != nil && !current.reading) else { return }
        current.reading = true
        current.following = true
        task?.cancel()
        task = Task { [weak self] in
            do {
                let page = try await reader.transcript(for: target.row, before: cursor)
                guard let self, selection === current, !Task.isCancelled else { return }
                guard target.matches(page.thread) else { throw ServiceFailure.changed }
                let history: FeedTranscript
                if older, let previous {
                    history = FeedTranscript(prefix: page, history: previous)
                } else {
                    history = FeedTranscript(head: page, history: previous)
                }
                let value = Cached(target: target, transcript: history, draft: nil, authorization: nil)
                remember(value)
                current.cached = value
                current.reading = false
                current.notice = WindowNotice(
                    target.entry.archived ? "Archived conversation" : "Read-only conversation")
                changed()
            } catch { self?.fail(current, error) }
        }
    }

    /// Read-only pages use the sidebar grant, never the editor underneath.
    func reload(using reader: SidebarReader) {
        guard let current = selection, current.following else { return }
        current.cached = nil
        read(current, using: reader)
    }

    func apply(_ changes: [MisoAPI.Change], using reader: SidebarReader) async {
        guard let current = selection, current.following else { return }
        if current.reading { await task?.value }
        guard !Task.isCancelled, selection === current, let old = current.cached else { return }
        do {
            let next = try old.transcript.applying(changes)
            guard next != old.transcript, current.target.matches(next.thread) else { return }
            let value = Cached(target: current.target, transcript: next, draft: nil, authorization: nil)
            current.cached = value
            remember(value)
            changed()
        } catch {
            reload(using: reader)
        }
    }

    /// Never project controls, permissions, files or text from the editor
    /// underneath this page. A cold destination shows only its trusted title.
    func presentation(in catalog: WorkspaceCatalog) -> ConnectedState? {
        guard let selection, selection.target.valid(in: catalog) else { return nil }
        let destination = selection.target
        let entry = destination.entry
        let account = destination.account
        var value = ConnectedState(
            project: destination.project?.name ?? entry.project, provider: entry.provider,
            accountID: account?.id ?? "", accountName: account?.name ?? entry.host,
            subscription: account?.subscription ?? false, projectID: entry.projectID,
            projectPath: destination.project?.path)
        value.browsing = true
        value.projectBinding = destination.binding
        value.projectAvailable = false
        value.selected = destination.id
        value.authorizationID = selection.cached?.authorization
        var row = ConnectedState.Row(
            id: entry.id, title: catalog.history[entry.id]?.title ?? entry.title,
            model: destination.row.model ?? "Default")
        row.age = WorkspaceAccess.age(entry.updatedAt)
        row.pinned = destination.row.pinned
        row.updatedAt = entry.updatedAt
        row.input = selection.cached?.draft ?? .init(worktree: entry.worktree)
        row.messages = WorkspaceAccess.messages(selection.cached?.transcript)
        value.hasOlder = !selection.reading && selection.cached?.transcript.before != nil
        value.notice = selection.notice?.text ?? (selection.cached == nil ? "Loading messages…" : nil)
        value.recovery = selection.notice?.action
        value.threads = [row]
        catalog.apply(to: &value)
        return value
    }
}
