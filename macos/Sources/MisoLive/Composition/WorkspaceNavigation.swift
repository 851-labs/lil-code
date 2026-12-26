import AppKit
import MisoClient
import MisoSDK
import QuartzCore

enum WorkspaceDestination {
    case newThread
    case addProject
    case project(String?)
    case account(String)
    case connect(LocalSelection)
}

/// A profile reader supplies the list, never an execution grant.
struct WorkspaceCatalog: Sendable, Equatable {
    var accounts: [ConnectedState.Account] = []
    var projects: [ConnectedState.Project] = []
    var harnesses: [ConnectedState.Harness] = []
    var history: [String: MisoAPI.ThreadRecord] = [:]
    var directory: ConversationDirectory?
    var projectBindings: [String: String] = [:]
    var deviceID: String?
    var snapshot: MisoAPI.Workspace?
}

extension LocalSetup {
    func selection(for accountID: String) async throws -> LocalSelection {
        guard let saved = try savedAccounts().first(where: { $0.id == accountID }) else {
            throw LocalSetupError.accountChanged
        }
        return saved.selection
    }
}

extension LiveApplication {
    /// Accepting the folder picker authorizes registration. File access is chosen in the composer.
    func addProject(in window: NSWindow, using service: LocalService) async throws -> LocalProject? {
        guard let folder = await chooseProject(window) else { return nil }
        try Task.checkCancellation()
        guard !quitting, !safety.frozen else { throw ServiceFailure.busy }
        let selected = try FileIdentity.project(folder)
        return try await setup.register(folder, using: service, selected: selected)
    }

    func updateCatalog(_ choices: WorkspaceCatalog, readAt: ContinuousClock.Instant = .now) {
        guard let next = sidebarChanges.receive(choices, readAt: readAt) else { return }
        if next != catalog { publishCatalog(next) }
    }

    func publishCatalog(_ choices: WorkspaceCatalog) {
        catalog = choices
        for window in windows.values { updateSidebar(in: window) }
        for draft in draftWindows.values {
            draft.browser.followArchive(in: catalog, using: sidebarReader)
            draft.render(catalog)
        }
    }

    func updateSidebar(in window: LiveWindow) {
        let scope = window.access.scope
        let editor = window.drafts.value.selected.flatMap { id -> String? in
            guard window.snapshot.phase != .denied, window.snapshot.phase != .unsupported,
                catalog.deviceID == scope.deviceID, let row = catalog.history[id], row.ownerID == scope.deviceID,
                row.accountID == scope.accountID, row.projectID == scope.projectID,
                row.agent == window.access.agent,
                row.projectID.flatMap({ catalog.projectBindings[$0] }) == scope.projectBinding
            else { return nil }
            return id
        }
        window.browser.followArchive(in: catalog, using: sidebarReader, editor: editor)
        window.catalog = catalog
    }

    func navigate(_ destination: WorkspaceDestination, in window: LiveWindow) {
        let id = window.id
        let original = window.access
        guard !quitting, !safety.frozen, !window.locked, window.browser.selection == nil, windows[id] === window,
            !closing.contains(id), switching[id] == nil, reconnecting[original.scope] == nil
        else { return }
        if let reason = safety.canPause([window]) {
            report(reason)
            return
        }
        if case .account(let id) = destination, let saved = catalog.accounts.first(where: { $0.id == id }),
            saved.needsConnection
        {
            repairAccount(saved, in: window.id)
            return
        }
        guard signingIn[id] == nil else { return }
        repairs[id] = nil
        switch destination {
        case .connect(let choice):
            window.pendingHarness = choice.provider.title
        case .account(let selected):
            if selected == original.scope.accountID {
                window.showAccountNotice(nil)
                window.surface.focus()
                return
            }
            window.pendingHarness = catalog.accounts.first(where: { $0.id == selected })?.provider
        case .project, .addProject:
            guard window.drafts.value.selected == nil, !window.surface.composing else { return }
            window.choosingProject = true
        case .newThread: break
        }
        let changeHarness = window.pendingHarness != nil
        let moving = (changeHarness || window.choosingProject) && window.drafts.value.selected == nil
        if moving, window.drafts.value.fresh.requestID != nil {
            window.pendingHarness = nil
            window.choosingProject = false
            report("Resolve the unconfirmed message before changing the project or harness.")
            return
        }
        window.locked = true
        if moving { window.surface.focus() }
        switching[id] = Task { [self, window] in
            defer {
                switching.removeValue(forKey: id)
                window.pendingHarness = nil
                window.choosingProject = false
                window.locked = false
                if windows[id] === window { window.surface.focus() }
            }
            do {
                var accountID = original.scope.accountID
                var projectID = original.scope.projectID
                var registered = false
                var connecting: LocalSelection?
                switch destination {
                case .account(let selected):
                    accountID = selected
                case .connect(let choice):
                    connecting = choice
                case .newThread: projectID = nil
                case .project(let selected):
                    projectID = selected
                case .addProject:
                    guard let project = try await addProject(in: window.surface.window, using: original.service)
                    else { return }
                    registered = true
                    projectID = project.id
                }
                if !registered && connecting == nil && accountID == original.scope.accountID
                    && projectID == original.scope.projectID
                {
                    return
                }
                if !moving { try await window.drafts.flush() }
                let service: LocalService
                let target: LocalWorkspace
                if changeHarness {
                    let selection: LocalSelection
                    if let connecting {
                        selection = connecting
                    } else {
                        selection = try await setup.selection(for: accountID)
                    }
                    service = controller(selection.launch)
                    target = try await setup.connect(
                        selection, using: service, restoring: connecting == nil, projectID: projectID,
                        makeCurrent: window.isPrimary)
                } else {
                    service = original.service
                    let binding = try await setup.binding(for: projectID, on: original.scope.deviceID)
                    guard registered || projectID.flatMap({ catalog.projectBindings[$0] }) == binding else {
                        throw LocalSetupError.trustRequired
                    }
                    let account = ConnectedState.Account(
                        id: accountID, name: original.account, provider: original.agent,
                        subscription: original.isSubscription)
                    target = try await setup.resume(
                        account: account, agent: original.agent, device: original.scope.deviceID,
                        projectID: projectID, binding: binding, using: service)
                }
                let access = try await WorkspaceAccess.connect(target, service: service)
                guard connecting != nil || access.scope.accountID == accountID,
                    access.scope.projectID == projectID,
                    access.scope.deviceID == original.scope.deviceID
                else { throw ServiceFailure.changed }
                // Carry the verified sidebar into the new editor. A local
                // settings snapshot alone would briefly drop every other
                // conversation and include folders that lost trust.
                let reader = try await SidebarReader.open(service)
                let readAt = ContinuousClock.now
                let choices = try await reader.read(setup)
                guard choices.deviceID == access.scope.deviceID,
                    choices.accounts.contains(where: { $0.id == access.scope.accountID }),
                    projectID.flatMap({ choices.projectBindings[$0] }) == access.scope.projectBinding
                else { throw ServiceFailure.changed }
                let editors = try await store.load(access.scope)
                indexDrafts(editors, in: access.scope)
                var displaced = false
                var saved = editors.first { $0.id == id } ?? SavedWindow(id: id)
                // New Thread returns to the project-free draft. Keep any
                // unfinished reply on its thread instead of reopening it.
                if case .newThread = destination { saved.selected = nil }
                try Task.checkCancellation()
                guard windows[id] === window, !quitting, !safety.frozen, reconnecting[access.scope] == nil
                else { throw ServiceFailure.busy }
                // Stop accepting edits only for the final local persistence
                // and swap. Never commit a partially composed IME candidate.
                if moving {
                    guard !window.surface.composing else {
                        report("Finish composing text before changing the project or harness.")
                        return
                    }
                    window.pendingHarness = nil
                    window.choosingProject = false
                    window.locked = true
                    try await window.drafts.flush()
                }
                var continuingDraft = moving
                if access.scope == original.scope {
                    // Repairing the original binding is a reconnect, not a
                    // request for a new conversation.
                    saved = window.drafts.value
                } else if changeHarness || moving {
                    guard !changeHarness || access.scope.projectBinding == original.scope.projectBinding else {
                        throw LocalSetupError.trustRequired
                    }
                    // A deliberate new chat never inherits an unrelated draft
                    // or its permission. Reopen Saved Draft can retrieve it.
                    let incoming = moving ? window.drafts.value.fresh : SavedDraft()
                    let fresh = changeHarness ? incoming : SavedDraft(text: incoming.text)
                    if !changeHarness && incoming.text.isEmpty {
                        saved.selected = nil
                        continuingDraft = false
                    } else {
                        if let parked = try await store.adopt(fresh, replacing: saved, for: access.scope) {
                            savedEditors[access.scope, default: []].insert(parked)
                            displaced = true
                        }
                        saved.selected = nil
                        saved.fresh = fresh
                    }
                    if moving, incoming != SavedDraft() {
                        // Persist the destination before retiring the previous
                        // copy. A failed write cannot consume unsent input.
                        var source = window.drafts.value
                        source.fresh = SavedDraft()
                        try await store.save(source, for: original.scope)
                        try await store.flush()
                    }
                }
                let previous = window.feed
                let feed = windows.values.first { $0.access.scope == access.scope }?.feed ?? access.feed()
                try window.switchWorkspace(
                    access, feed: feed, saved: saved, store: store, movingFreshDraft: continuingDraft)
                if displaced { window.showSavedDraft() }
                updateCatalog(choices, readAt: readAt)
                observeSidebar(using: service, reader: reader)
                if !windows.values.contains(where: { $0.feed === previous }) { await previous.close() }
            } catch {
                guard !Task.isCancelled, !quitting else { return }
                if case .connect(let choice) = destination {
                    accountFailed(error, selection: choice, in: id)
                } else if case .account(let selected) = destination,
                    let choice = try? await setup.selection(for: selected)
                {
                    accountFailed(error, selection: choice, in: id)
                } else {
                    report(Self.reason(for: error))
                }
            }
        }
    }
}

@MainActor enum ProjectPicker {
    static func makePanel() -> NSOpenPanel {
        let picker = NSOpenPanel()
        picker.canChooseDirectories = true
        picker.canChooseFiles = false
        picker.allowsMultipleSelection = false
        picker.message = "Choose a folder you trust. New threads start with no project access."
        picker.prompt = "Add Project"
        return picker
    }

    static func choose(in window: NSWindow) async -> URL? {
        await choose(in: window, directory: nil)
    }

    static func choose(in window: NSWindow, directory: URL?) async -> URL? {
        // Commit picker dismissal and the pending state before AppKit starts the open panel service.
        window.displayIfNeeded()
        CATransaction.flush()
        let picker = makePanel()
        if let directory { picker.directoryURL = directory }
        guard await picker.beginSheetModal(for: window) == .OK else { return nil }
        return picker.url?.standardizedFileURL.resolvingSymlinksInPath()
    }
}
