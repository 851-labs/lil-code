import AppKit
import LilCodeClient
import LilCodeSDK
import Observation

@MainActor final class LiveWindow {
    private(set) var drafts: WindowDrafts
    let surface: ConnectedWindow
    let isPrimary: Bool
    var id: UUID { drafts.value.id }
    private(set) var access: WorkspaceAccess
    private(set) var feed: WorkspaceFeed
    private(set) var snapshot = WorkspaceView()
    private(set) var display: ConnectedState
    private var conversations: ConversationFeature { surface.conversations }
    var reviewOpen: Bool { conversations.reviewOpen }
    private var observer: Task<Void, Never>?
    private var selection: Task<Void, Never>?
    let browser = ConversationBrowser()
    var openConversation: (String) -> Void = { _ in }
    var organize: (SidebarEdit) -> Void = { _ in }
    var olderPage: (ConversationBrowser.Selection) -> Void = { _ in }
    private var notice: WindowNotice? {
        get { conversations.notice }
        set { conversations.notice = newValue }
    }
    private var freshIdentity: UUID
    private var authorizationIDs: [DraftScope: UUID]
    private(set) var connectionNotice: WindowNotice?
    func showAccountNotice(_ value: WindowNotice?) {
        connectionNotice = value
        render()
    }
    func showSavedDraft() {
        guard notice == nil else { return }
        notice = WindowNotice("Reopen Saved Draft", .reopenDraft)
        render()
    }

    func clearSavedDraftNotice() {
        if notice?.action == .reopenDraft {
            notice = nil
            render()
        }
    }
    var recoverAccount: (ConnectedState.Recovery) -> Void = { _ in }
    var chooseHarness: (String) -> Void = { _ in }
    private var closed = false
    var pendingHarness: String?
    var choosingProject = false
    var locked = false { didSet { render() } }
    var busy: Bool { conversations.busy }
    var newWindow: () -> Void = {}
    var reopenDraft: () -> Void = {}
    var navigate: (WorkspaceDestination) -> Void = { _ in }
    var catalog = WorkspaceCatalog() {
        didSet {
            browser.invalidate(catalog)
            render()
        }
    }
    var reconnect: () -> Void = {}
    var setup: () -> Void = {}
    var confirm = confirmApproval

    init(
        access: WorkspaceAccess, feed: WorkspaceFeed, store: DraftStore, saved: SavedWindow,
        preferences: DisplayPreferences = .init(), updates: (any UpdateCommands)? = nil,
        initial: ConnectedWindow? = nil,
        freshIdentity: UUID = UUID(), isPrimary: Bool = true, initialRow: LilCodeAPI.ThreadRecord? = nil
    ) {
        self.access = access
        self.isPrimary = isPrimary
        self.freshIdentity = freshIdentity
        authorizationIDs = [access.scope: UUID()]
        self.feed = feed
        drafts = WindowDrafts(saved, writer: store.writer(for: access.scope))
        if let initialRow, initialRow.threadID == saved.selected, access.permits(initialRow) {
            snapshot.threads = [initialRow]
        }
        display = access.presentation(
            snapshot: snapshot, saved: saved, mutation: false, locked: false, notice: nil)
        display.authorizationID = authorizationIDs[access.scope]
        display.freshIdentity = freshIdentity
        if let initial {
            surface = initial
            surface.render(display)
        } else {
            surface = ConnectedWindow(state: display, preferences: preferences, updates: updates)
        }
        bindConversations()
        surface.onIntent = { [weak self] intent in self?.handle(intent) }
        browser.changed = { [weak self] in self?.render() }
        observeSaveProblem()
        observe()
    }

    func attach(_ replacement: WorkspaceAccess, feed: WorkspaceFeed, after retiring: Task<Void, Never>? = nil)
        throws
    {
        guard !closed, !busy, replacement.scope == access.scope, replacement.agent == access.agent,
            replacement.isSubscription == access.isSubscription
        else { throw ServiceFailure.changed }
        observer?.cancel()
        selection?.cancel()
        browser.cancel(clear: true)
        self.feed = feed
        access = replacement
        bindConversations()
        snapshot = WorkspaceView()
        notice = nil
        render()
        observe(after: retiring)
    }

    /// Keep the real editor, its undo managers and the physical window. The
    /// old observer cannot publish after this swap, even if it was mid-refresh.
    func switchWorkspace(
        _ next: WorkspaceAccess, feed nextFeed: WorkspaceFeed, saved: SavedWindow, store: DraftStore,
        movingFreshDraft: Bool = false, initialRow: LilCodeAPI.ThreadRecord? = nil
    ) throws {
        guard !closed, !busy, saved.id == id else { throw ServiceFailure.busy }
        let cached = browser.selection?.cached
        if let initialRow {
            guard !locked, browser.selection?.target.id == saved.selected,
                initialRow.threadID == saved.selected, next.permits(initialRow)
            else { throw ServiceFailure.changed }
        } else if !locked {
            throw ServiceFailure.busy
        }
        browser.cancel()
        selection?.cancel()
        observer?.cancel()
        drafts = WindowDrafts(saved, writer: store.writer(for: next.scope))
        observeSaveProblem()
        access = next
        if authorizationIDs[next.scope] == nil { authorizationIDs[next.scope] = UUID() }
        if !movingFreshDraft { freshIdentity = UUID() }
        connectionNotice = nil
        feed = nextFeed
        bindConversations()
        snapshot = WorkspaceView()
        if let initialRow {
            snapshot.threads = [initialRow]
            if let cached, cached.authorization == authorizationIDs[next.scope],
                cached.target.matches(initialRow)
            {
                snapshot.transcripts[initialRow.threadID] = cached.transcript
            }
        }
        notice = nil
        render()
        observe()
    }

    // Only a change in save status needs to redraw the window. Keystrokes
    // and completions from a retired workspace must not move the editor.
    private func observeSaveProblem() {
        withObservationTracking {
            _ = drafts.problem
        } onChange: { [weak self, weak drafts] in
            Task { @MainActor in
                guard let self, !self.closed, self.drafts === drafts else { return }
                self.observeSaveProblem()
                self.render()
            }
        }
    }

    private func observe(after retiring: Task<Void, Never>? = nil) {
        observer = Task { [weak self, feed, id, drafts] in
            await retiring?.value
            guard !Task.isCancelled else { return }
            let stream = await feed.observe(window: id, selected: drafts.value.selected)
            for await value in stream {
                guard !Task.isCancelled, let self, !closed, self.feed === feed else { return }
                if value.phase == .connecting, !snapshot.threads.isEmpty { continue }
                if value.phase == .denied || value.phase == .unsupported { browser.cancel(clear: true) }
                snapshot = value
                render()
            }
        }
    }

    func disconnect() {
        closed = true
        browser.cancel(clear: true)
        observer?.cancel()
        selection?.cancel()
        conversations.disconnect()
        surface.onIntent = { _ in }
        // Stream cancellation removes this observer by subscription ID. An
        // unconditional remove could dislodge a window reopened under the same ID.
    }

    private func render() {
        guard !closed else { return }
        if let page = browser.presentation(in: catalog) {
            display = page
            surface.render(display)
            return
        }
        let feedback = drafts.problem ? WindowNotice("Draft not saved · Try again", .refresh) : notice
        display = access.presentation(
            snapshot: snapshot, saved: drafts.value, mutation: busy, locked: locked, notice: feedback)
        display.authorizationID = authorizationIDs[access.scope]
        display.freshIdentity = freshIdentity
        display.choosingProject = choosingProject
        if let connectionNotice {
            display.notice = connectionNotice.text
            display.recovery = connectionNotice.action
            display.canSend = false
        }
        if locked, let pendingHarness {
            if drafts.value.selected == nil {
                display.connectingTo = pendingHarness
                display.notice = nil
            } else {
                display.notice = "Starting a new chat with \(pendingHarness)…"
            }
            display.recovery = nil
        }
        if catalog.deviceID == nil || catalog.deviceID == access.scope.deviceID {
            catalog.apply(to: &display)
        }
        surface.render(display)
    }

    private func rememberSelection() {
        guard browser.selection == nil, snapshot.phase == .ready,
            let id = drafts.value.selected, let transcript = snapshot.transcripts[id],
            let target = ConversationTarget(id, in: catalog), target.resumable,
            target.matches(transcript.thread), access.permits(transcript.thread),
            target.binding == access.scope.projectBinding
        else { return }
        browser.remember(
            .init(
                target: target, transcript: transcript,
                draft: drafts.value.reply(
                    to: id, worktree: target.entry.worktree, base: target.row.location.base ?? "HEAD"),
                authorization: authorizationIDs[access.scope]))
    }

    func browse(_ target: ConversationTarget) -> ConversationBrowser.Selection {
        rememberSelection()
        conversations.navigated()
        return browser.begin(target)
    }

    func finishRequest() async {
        await conversations.finishRequest()
    }

    private func selected(_ id: String?) {
        rememberSelection()
        browser.cancel()
        conversations.navigated()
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
        guard !closed else { return }
        if locked {
            // Keep accepting native text edits during provider readiness checks.
            // No other action, including a permission change, can cross the switch.
            guard display.acceptsDraftEdits, case .edit(nil, let input) = intent else { return }
            drafts.editWhileConnecting(input.text)
            return
        }
        if let page = browser.selection {
            switch intent {
            case .select, .newWindow, .organize: break
            case .loadOlder(let id) where id == page.target.id && display.hasOlder:
                olderPage(page)
                return
            case .recover(.refresh):
                openConversation(page.target.id)
                return
            default: return
            }
        }
        let current = drafts.value.selected
        switch intent {
        case .organize(let edit):
            guard !reviewOpen else { return }
            organize(edit)
        case .addAccount: setup()
        case .chooseHarness(let tool):
            guard catalog.harnesses.contains(where: { $0.id == tool }) else { return }
            chooseHarness(tool)
        case .chooseAccount(let account):
            guard catalog.accounts.contains(where: { $0.id == account }) else { return }
            navigate(.account(account))
        case .chooseProject(let project):
            guard current == nil, project != access.scope.projectID,
                project == nil || catalog.projects.contains(where: { $0.id == project })
            else { return }
            navigate(.project(project))
        case .addProject:
            guard current == nil else { return }
            navigate(.addProject)
        case .edit(let id, let input):
            guard !display.browsing else { return }
            let pending = drafts.input(id)?.requestID != nil
            guard
                drafts.edit(
                    input, in: id, hasProject: access.scope.projectID != nil, canApprove: access.hasApproval)
            else { return }
            if notice != nil || pending {
                notice = nil
                render()
            }
        case .select(let id):
            guard !surface.composing, !reviewOpen else { return }
            if id == nil, access.scope.projectID != nil {
                rememberSelection()
                browser.cancel()
                navigate(.newThread)
                return
            }
            if let id {
                guard let row = display.threads.first(where: { $0.id == id }) else { return }
                if let target = ConversationTarget(id, in: catalog),
                    !target.resumable || !access.permits(target.row)
                        || target.binding != access.scope.projectBinding
                        || !snapshot.threads.contains(where: { target.matches($0) })
                {
                    openConversation(id)
                    return
                }
                if row.owner != nil && !snapshot.threads.contains(where: { $0.threadID == id }) { return }
            }
            selected(id)
        case .loadOlder(let id):
            guard id == current, display.hasOlder else { return }
            Task { [feed] in await feed.older(threadID: id) }
        case .recover(.setup): setup()
        case .recover(.signIn): recoverAccount(.signIn)
        case .recover(.cancelSignIn): recoverAccount(.cancelSignIn)
        case .recover(.reconnect): reconnect()
        case .recover(.retry): return
        case .recover(.refresh):
            if drafts.problem { conversations.retrySave() } else { refresh() }
        case .newWindow: newWindow()
        case .reopenDraft, .recover(.reopenDraft): reopenDraft()
        }
    }

    private func refresh() {
        notice = nil
        render()
        Task { [feed] in await feed.refresh() }
    }

    private func bindConversations() {
        let refresh: @MainActor () async -> Void = { [feed] in await feed.refresh() }
        let client = ConversationClient(for: drafts, refresh: refresh) { [weak self, feed] request in
            guard let self, !closed, !locked, browser.selection == nil, self.feed === feed else {
                throw ConversationFailure.changed
            }
            return try access.operation(for: request, in: snapshot, display: display) {
                [weak self] details, allow, reply in
                guard let self else { return }
                self.confirm(self.surface.window, details, allow, reply)
            }
        }
        conversations.bind(client, drafts: drafts)
        conversations.composing = { [weak surface] in surface?.composing == true }
        conversations.selected = { [weak self] in self?.selected($0) }
        conversations.changed = { [weak self] in self?.render() }
    }
}
