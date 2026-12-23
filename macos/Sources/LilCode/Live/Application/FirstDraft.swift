import AppKit
import LilCodeClient

/// The first editor can be used without a provider. No run client, billable
/// action or default project access exists before a verified connection.
@MainActor final class FirstDraft {
    enum KeychainRetry: Equatable {
        case discover
        case connect(LocalSelection, restoring: Bool, account: String?, thread: String?)
    }

    let id = UUID()
    let freshIdentity = UUID()
    let isPrimary: Bool
    let surface: ConnectedWindow
    var project: ConnectedState.Project?
    var projectBinding: String?
    var input = ConnectedState.Input()
    var hasInput: Bool { SavedDraft(input) != SavedDraft() || surface.composing }
    var pending: LocalSelection?
    var notice: WindowNotice? {
        didSet { keychainRetry = nil }
    }
    private(set) var keychainRetry: KeychainRetry?
    var choosingProject = false

    var acceptsDiscoveryNotice: Bool {
        if case .connect = keychainRetry { return false }
        return pending == nil
    }

    func keychainBlocked(_ retry: KeychainRetry, needsApproval: Bool) {
        notice = needsApproval ? .allowKeychain : WindowNotice("Keychain unavailable · Retry", .reconnect)
        keychainRetry = retry
    }

    init(preferences: DisplayPreferences, updates: (any UpdateCommands)?, isPrimary: Bool) {
        self.isPrimary = isPrimary
        surface = ConnectedWindow(
            state: ConnectedState(
                project: "No project", provider: "", accountID: "", accountName: "", subscription: false),
            preferences: preferences, updates: updates)
    }

    func render(_ catalog: WorkspaceCatalog) {
        var state = ConnectedState(
            project: project?.name ?? "No project", provider: pending?.provider.title ?? "", accountID: "",
            accountName: "", subscription: pending?.isSubscription ?? false, projectID: project?.id,
            projectPath: project?.path)
        state.fresh = input
        state.freshIdentity = freshIdentity
        state.projectBinding = projectBinding
        state.canRequestApproval = project != nil
        state.projectAvailable = project != nil && catalog.projects.contains(where: { $0 == project })
        state.connectingTo = pending?.provider.title
        state.locked = state.connecting || choosingProject
        state.notice = notice?.text
        state.recovery = notice?.action
        catalog.apply(to: &state)
        surface.render(state)
    }

    func mayDiscard(visible: Bool) -> Bool {
        guard !surface.input.isEmpty || surface.composing else { return true }
        guard visible else { return false }
        let alert = NSAlert()
        alert.messageText = "Discard your draft?"
        alert.informativeText = "Your account isn’t connected yet. This message is only in this window."
        alert.addButton(withTitle: "Keep Draft")
        alert.addButton(withTitle: "Discard").hasDestructiveAction = true
        return alert.runModal() == .alertSecondButtonReturn
    }
}

extension LiveApplication {
    func surface(_ id: UUID?) -> ConnectedWindow? {
        guard let id else { return nil }
        return draftWindows[id]?.surface ?? windows[id]?.surface
    }

    var frontID: UUID? {
        let key = NSApp.keyWindow
        return draftWindows.first(where: { $0.value.surface.window === key })?.key
            ?? windows.first(where: { $0.value.surface.window === key })?.key
            ?? draftWindows.keys.first ?? windows.keys.first
    }

    @discardableResult
    func startDraft(after previous: ConnectedWindow? = nil, welcome: LocalSetupPanel? = nil) -> FirstDraft {
        let draft = FirstDraft(
            preferences: displayPreferences, updates: updates, isPrimary: previous == nil)
        draftWindows[draft.id] = draft
        draft.surface.onIntent = { [weak self, weak draft] intent in
            guard let self, let draft, draftWindows[draft.id] === draft else { return }
            handle(intent, in: draft)
        }
        draft.surface.requestClose = { [weak self, weak draft] in
            guard let self, let draft else { return true }
            guard !safety.frozen, !quitting, !draft.choosingProject else { return false }
            if draftWindows.count == 1 && windows.isEmpty && presentWindows {
                NSApp.terminate(nil)
                return false
            }
            return draft.mayDiscard(visible: presentWindows)
        }
        draft.surface.didClose = { [weak self, id = draft.id] in
            guard let self else { return }
            draftWindows[id] = nil
            repairs[id] = nil
            signingIn.removeValue(forKey: id)?.cancel()
            switching.removeValue(forKey: id)?.cancel()
            if setupWindowID == id { dismissSetup() }
        }
        draft.render(catalog)
        if presentWindows {
            draft.surface.show(
                cascadeFrom: previous.map {
                    .init(x: $0.window.frame.minX + 20, y: $0.window.frame.maxY - 20)
                })
            if let welcome {
                draft.surface.welcome()
                welcome.depart(over: draft.surface.window)
            }
        } else {
            draft.surface.focus()
            welcome?.close()
        }
        return draft
    }

    private func handle(_ intent: WindowIntent, in draft: FirstDraft) {
        guard !quitting, !safety.frozen else { return }
        if case .edit(nil, let input) = intent {
            guard input.isAllowed(isReply: false, hasProject: draft.project != nil, canApprove: true)
            else { return }
            draft.input = input
            return
        }
        guard draft.pending == nil, !draft.choosingProject else { return }
        let id = draft.id
        switch intent {
        case .newWindow: startDraft(after: draft.surface)
        case .chooseHarness(let tool): chooseHarness(tool, in: id)
        case .chooseAccount(let account):
            guard let value = catalog.accounts.first(where: { $0.id == account }) else { return }
            if value.needsConnection {
                repairAccount(value, in: id)
            } else {
                connectSaved(account, in: draft)
            }
        case .select(let selected?):
            guard
                let row = catalog.history.first(where: {
                    $0.threadID == selected && $0.projectID == draft.project?.id
                }),
                let owner = row.accountID
            else { return }
            connectSaved(owner, in: draft, thread: selected)
        case .addAccount, .recover(.setup): showAccounts(in: id)
        case .recover(.signIn), .recover(.cancelSignIn): recoverAccount(in: id)
        case .recover(.refresh):
            if draft.keychainRetry == nil { discoverTools() }
        case .recover(.reconnect):
            guard opening == nil, panel == nil, draft.notice?.action == .reconnect else { return }
            let allow = draft.notice == .allowKeychain
            let retry = draft.keychainRetry
            draft.notice = nil
            func resume() {
                if case .connect(let selection, let restoring, let account, let thread) = retry {
                    connect(selection, restoring: restoring, in: id, account: account, thread: thread)
                } else {
                    draft.render(catalog)
                    discoverTools()
                }
            }
            if allow, retry != nil, let previewCredentials {
                previewCredentials.withApproval { resume() }
            } else {
                resume()
            }
        case .addProject: selectProject(nil, adding: true, in: draft)
        case .chooseProject(let project): selectProject(project, adding: false, in: draft)
        default: break
        }
    }

    private func selectProject(_ requestedID: String?, adding: Bool, in draft: FirstDraft) {
        guard !draft.surface.composing, switching[draft.id] == nil else { return }
        draft.choosingProject = true
        draft.render(catalog)
        switching[draft.id] = Task { [self] in
            defer {
                switching[draft.id] = nil
                draft.choosingProject = false
                draft.render(catalog)
                draft.surface.focus()
            }
            do {
                // The first click can precede tool discovery. Keep that
                // intent until the app has a service for project registration.
                if service == nil { await discovery?.value }
                try Task.checkCancellation()
                guard let service, draftWindows[draft.id] === draft, !quitting, !safety.frozen else {
                    throw ServiceFailure.busy
                }
                var projectID = requestedID
                if adding {
                    guard let project = try await addProject(in: draft.surface.window, using: service) else {
                        return
                    }
                    projectID = project.id
                }
                let reader = try await SidebarReader.open(service)
                let choices = try await reader.read(setup)
                let project = choices.projects.first { $0.id == projectID }
                guard projectID == nil || project != nil else { throw LocalSetupError.trustRequired }
                let binding = try await setup.binding(for: projectID, on: choices.deviceID)
                try Task.checkCancellation()
                draft.project = project
                draft.projectBinding = binding
                draft.input = .init(text: draft.input.text)
                draft.notice = nil
                updateCatalog(choices)
            } catch {
                guard !Task.isCancelled else { return }
                if case ServiceFailure.credentials = error, previewCredentials?.needsApproval == true {
                    if draft.keychainRetry == nil { draft.keychainBlocked(.discover, needsApproval: true) }
                } else {
                    report(Self.reason(for: error))
                }
            }
        }
    }
}

extension LocalSetup {
    func binding(for id: String?, on device: String?) async throws -> String? {
        guard let id else { return nil }
        guard let settings = try readSettings(), settings.deviceID == device,
            let record = settings.projects.first(where: { $0.value.id == id })
        else {
            throw LocalSetupError.trustRequired
        }
        try record.verify()
        return "\(record.folder.device):\(record.folder.inode)"
    }
}
