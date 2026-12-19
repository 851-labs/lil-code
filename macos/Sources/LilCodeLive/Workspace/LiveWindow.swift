import AppKit
import LilCodeClient
import LilCodeSDK

@MainActor final class LiveWindow {
    let drafts: WindowDrafts
    let surface: ConnectedWindow
    var id: UUID { drafts.value.id }
    private(set) var access: WorkspaceAccess
    private(set) var feed: WorkspaceFeed
    private(set) var snapshot = WorkspaceView()
    private(set) var display: ConnectedState
    private(set) var reviewOpen = false
    private var action: Task<Void, Never>?
    private var observer: Task<Void, Never>?
    private var selection: Task<Void, Never>?
    private var navigation: UInt64 = 0
    private var notice: WindowNotice?
    private var closed = false
    var locked = false { didSet { render() } }
    var busy: Bool { action != nil || reviewOpen }
    var newWindow: () -> Void = {}
    var reconnect: () -> Void = {}
    var setup: () -> Void = {}
    var confirm = confirmApproval

    init(
        access: WorkspaceAccess, feed: WorkspaceFeed, store: DraftStore, saved: SavedWindow,
        defaults: UserDefaults? = nil, updates: (any UpdateCommands)? = nil
    ) {
        self.access = access
        self.feed = feed
        drafts = WindowDrafts(saved, store: store, scope: access.scope)
        display = access.presentation(
            snapshot: snapshot, saved: saved, mutation: false, locked: false, notice: nil)
        surface = ConnectedWindow(state: display, defaults: defaults, updates: updates)
        surface.onIntent = { [weak self] intent in self?.handle(intent) }
        drafts.onError = { [weak self] in self?.render() }
        observe()
    }

    func attach(_ replacement: WorkspaceAccess, feed: WorkspaceFeed, after retiring: Task<Void, Never>? = nil)
        throws
    {
        guard !closed, !busy, replacement.scope == access.scope, replacement.agent == access.agent,
            replacement.mode == access.mode
        else { throw ServiceFailure.changed }
        observer?.cancel()
        selection?.cancel()
        self.feed = feed
        access = replacement
        snapshot = WorkspaceView()
        notice = nil
        render()
        observe(after: retiring)
    }

    private func observe(after retiring: Task<Void, Never>? = nil) {
        observer = Task { [weak self, feed, id, drafts] in
            await retiring?.value
            guard !Task.isCancelled else { return }
            let stream = await feed.observe(window: id, selected: drafts.value.selected)
            for await value in stream {
                guard !Task.isCancelled, let self, !closed, self.feed === feed else { return }
                snapshot = value
                render()
            }
        }
    }

    func disconnect() {
        closed = true
        observer?.cancel()
        selection?.cancel()
        action?.cancel()
        surface.onIntent = { _ in }
        // Stream cancellation removes this observer by subscription ID. An
        // unconditional remove could dislodge a window reopened under the same ID.
    }

    private func render() {
        guard !closed else { return }
        let feedback = drafts.problem ? WindowNotice("Draft not saved · Try again", .refresh) : notice
        display = access.presentation(
            snapshot: snapshot, saved: drafts.value, mutation: busy, locked: locked, notice: feedback)
        surface.render(display)
    }

    private func selected(_ id: String?) {
        navigation &+= 1
        drafts.select(id)
        notice = nil
        selection?.cancel()
        selection = Task { [feed, windowID = self.id] in
            guard !Task.isCancelled else { return }
            await feed.select(window: windowID, threadID: id)
        }
        render()
    }

    func handle(_ intent: WindowIntent) {
        guard !locked, !closed else { return }
        let current = drafts.value.selected
        switch intent {
        case .edit(let id, let input):
            guard id == current else { return }
            let prior = drafts.input(id)
            var changed = SavedDraft(input)
            if let prior, prior.input == input, prior.text.utf8.elementsEqual(input.text.utf8) {
                changed.requestID = prior.requestID
                changed.explicitChat = prior.explicitChat
            }
            drafts.edit(changed, in: id)
            if notice != nil || prior?.requestID != nil {
                notice = nil
                render()
            }
        case .select(let id):
            guard id == nil || display.threads.contains(where: { $0.id == id }) else { return }
            selected(id)
        case .send(let id):
            guard id == current, display.canSend else { return }
            submit(id)
        case .stop(let id):
            guard id == current, display.canStop, let row = snapshot.transcripts[id]?.thread else { return }
            perform { [access] in try await access.cancel(row) }
        case .decide(let id, let request, let details, let allow):
            guard id == current, display.canDecide, !busy, let history = snapshot.transcripts[id] else { return }
            let shown = access.review(history.thread, pending: history.pending)
            guard shown.approval?.approvalID == request, shown.details.utf8.elementsEqual(details.utf8) else {
                refresh()
                return
            }
            reviewOpen = true
            render()
            confirm(surface.window, shown.details, allow) { [weak self] accepted in
                guard let self, !closed, reviewOpen else { return }
                reviewOpen = false
                guard accepted, !locked, drafts.value.selected == id else {
                    render()
                    return
                }
                perform { [access] in try await access.decide(allow ? .allowOnce : .deny, shown: shown) }
            }
        case .loadOlder(let id):
            guard id == current, display.hasOlder else { return }
            Task { [feed] in await feed.older(threadID: id) }
        case .recover(.setup): setup()
        case .recover(.reconnect): reconnect()
        case .recover(.retry):
            guard display.recovery == .retry, drafts.input(current)?.requestID != nil else { return }
            submit(current)
        case .recover(.refresh):
            if drafts.problem { perform { [drafts] in try await drafts.flush() } } else { refresh() }
        case .newWindow: newWindow()
        }
    }

    private func refresh() {
        notice = nil
        render()
        Task { [feed] in await feed.refresh() }
    }

    private func submit(_ id: String?) {
        guard !busy, var input = drafts.input(id),
            !input.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return }
        if let id {
            guard let row = snapshot.transcripts[id]?.thread, access.permits(row) else { return }
        }
        if input.requestID == nil {
            input.requestID = UUID().uuidString
            if id == nil && access.explicitChat { input.explicitChat = true }
        }
        let request: LilCodeAPI.PreparedMutation<LilCodeAPI.Receipt>
        do {
            request = try access.prepare(input, threadID: id)
        } catch {
            notice = WindowNotice("Check the message length, access and branch before sending.")
            render()
            return
        }
        let intent = navigation
        let submitted = input
        drafts.edit(input, in: id)
        perform { [self] in
            // A lost response can be retried under the same scope, even after relaunch.
            try await drafts.flush()
            let result = try await access.submit(request)
            try Task.checkCancellation()
            if drafts.acknowledge(submitted, in: id), intent == navigation, !surface.composing {
                selected(result.threadID)
            }
            try await drafts.flush()
        }
    }

    private func perform(_ operation: @escaping @MainActor () async throws -> Void) {
        guard !busy else { return }
        notice = nil
        action = Task { [weak self] in
            guard let self, !closed else { return }
            do {
                try await operation()
            } catch {
                if !Task.isCancelled {
                    switch error {
                    case LocalSetupError.projectsUnsupported:
                        notice = WindowNotice("Project Coding needs a server update · Review setup", .setup)
                    case ServiceFailure.changed:
                        notice = WindowNotice("The request changed · Refresh", .refresh)
                    case ServiceFailure.denied, LilCodeAPI.Failure.server(401, _, _),
                        LilCodeAPI.Failure.server(403, _, _):
                        notice = WindowNotice("Access denied · Check your account", .setup)
                    case LilCodeAPI.Failure.server(409, _, _):
                        notice = WindowNotice("The server state changed · Refresh", .refresh)
                    default:
                        if drafts.input(drafts.value.selected)?.requestID == nil {
                            notice = WindowNotice("Couldn’t confirm the result · Refresh", .refresh)
                        }
                    }
                }
            }
            action = nil
            guard !closed else { return }
            render()
            await feed.refresh()
        }
        render()
    }
}
