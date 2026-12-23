import AppKit
import LilCodeClient
import LilCodeSDK

enum WorkspaceDestination {
    case addProject
    case project(String?)
    case account(String)
    case connect(LocalSelection)
    case conversation(String, accountID: String)
}

/// The catalog only describes destinations. A click always reconnects using
/// the stored binding and rechecks the selected folder on the server.
struct WorkspaceCatalog: Sendable {
    var accounts: [ConnectedState.Account] = []
    var projects: [ConnectedState.Project] = []
    var pendingProjectNames: [String] = []
    var harnesses: [ConnectedState.Harness] = []
    var history: [LilCodeAPI.ThreadRecord] = []
    var deviceID: String?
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

    func updateCatalog(_ choices: WorkspaceCatalog) {
        catalog = choices
        for window in windows.values { window.catalog = choices }
        for draft in draftWindows.values { draft.render(choices) }
    }

    func navigate(_ destination: WorkspaceDestination, in window: LiveWindow) {
        let id = window.id
        let original = window.access
        guard !quitting, !safety.frozen, !window.locked, windows[id] === window,
            !closing.contains(id), switching[id] == nil, reconnecting[original.scope] == nil
        else { return }
        if let reason = safety.canPause([window]) {
            report(reason)
            return
        }
        window.clearBlockedDestination()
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
        default: break
        }
        let changeHarness = window.pendingHarness != nil
        let moving = changeHarness && window.drafts.value.selected == nil
        if moving, window.drafts.value.fresh.requestID != nil {
            window.pendingHarness = nil
            report("Resolve the unconfirmed message before changing harnesses.")
            return
        }
        window.locked = true
        if moving { window.surface.focus() }
        switching[id] = Task { [self, window] in
            var retry = destination
            defer {
                switching.removeValue(forKey: id)
                window.pendingHarness = nil
                window.locked = false
                if (changeHarness || presentWindows) && windows[id] === window { window.surface.focus() }
            }
            do {
                var accountID = original.scope.accountID
                var projectID = original.scope.projectID
                var registered = false
                var threadID: String?
                var connecting: LocalSelection?
                switch destination {
                case .conversation(let thread, let owner):
                    guard
                        catalog.history.contains(where: {
                            $0.threadID == thread && $0.accountID == owner && $0.projectID == projectID
                        })
                    else { throw ServiceFailure.changed }
                    accountID = owner
                    threadID = thread
                case .account(let selected):
                    accountID = selected
                case .connect(let choice):
                    connecting = choice
                case .project(let selected):
                    projectID = selected
                case .addProject:
                    guard let project = try await addProject(in: window.surface.window, using: original.service)
                    else { return }
                    registered = true
                    projectID = project.id
                    // The picker has already registered the folder. On retry
                    // recheck the saved identity without asking for it again.
                    retry = .project(project.id)
                }
                if !registered && connecting == nil && accountID == original.scope.accountID
                    && projectID == original.scope.projectID
                {
                    return
                }
                if !moving { try await window.drafts.flush() }
                let selection: LocalSelection
                if let connecting {
                    selection = connecting
                } else {
                    selection = try await setup.selection(for: accountID)
                }
                let service = controller(selection.launch)
                let target = try await setup.connect(
                    selection, using: service, restoring: connecting == nil, projectID: projectID,
                    makeCurrent: window.isPrimary)
                let access = try await WorkspaceAccess.connect(target, service: service)
                guard connecting != nil || access.scope.accountID == accountID,
                    access.scope.projectID == projectID,
                    access.scope.deviceID == original.scope.deviceID
                else { throw ServiceFailure.changed }
                // Carry the verified sidebar into the new editor. A local
                // settings snapshot alone would briefly drop every other
                // conversation and include folders that lost trust.
                let reader = try await SidebarReader.open(service)
                let choices = try await reader.read(setup)
                guard choices.deviceID == access.scope.deviceID else { throw ServiceFailure.changed }
                let editors = try await store.load(access.scope)
                indexDrafts(editors, in: access.scope)
                var displaced = false
                var saved = editors.first { $0.id == id } ?? SavedWindow(id: id)
                // New Thread returns to the project-free draft. Keep any
                // unfinished reply on its thread instead of reopening it.
                if case .project(nil) = destination { saved.selected = nil }
                if let threadID {
                    try await access.verifyConversation(threadID)
                    saved.selected = threadID
                }
                try Task.checkCancellation()
                guard windows[id] === window, !quitting, !safety.frozen, reconnecting[access.scope] == nil
                else { throw ServiceFailure.busy }
                // Stop accepting edits only for the final local persistence
                // and swap. Never commit a partially composed IME candidate.
                if moving {
                    guard !window.surface.composing else {
                        report("Finish composing text before changing harnesses.")
                        return
                    }
                    window.pendingHarness = nil
                    window.locked = true
                    try await window.drafts.flush()
                }
                if changeHarness && access.scope == original.scope {
                    // Repairing the original binding is a reconnect, not a
                    // request for a new conversation.
                    saved = window.drafts.value
                } else if changeHarness {
                    guard access.scope.projectBinding == original.scope.projectBinding else {
                        throw LocalSetupError.trustRequired
                    }
                    // A deliberate new chat never inherits an unrelated draft
                    // or its permission. Reopen Saved Draft can retrieve it.
                    let fresh = moving ? window.drafts.value.fresh : SavedDraft()
                    if let parked = try await store.adopt(fresh, replacing: saved, for: access.scope) {
                        savedEditors[access.scope, default: []].insert(parked)
                        displaced = true
                    }
                    saved.selected = nil
                    saved.fresh = fresh
                    if moving, fresh != SavedDraft() {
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
                    access, feed: feed, saved: saved, store: store, movingFreshDraft: moving)
                if displaced { window.showSavedDraft() }
                updateCatalog(choices)
                observeSidebar(using: service, reader: reader)
                if !windows.values.contains(where: { $0.feed === previous }) { await previous.close() }
            } catch {
                guard !Task.isCancelled, !quitting else { return }
                if case ServiceFailure.credentials = error, previewCredentials?.needsApproval == true {
                    window.offerKeychainAccess(for: retry)
                } else if case .connect(let choice) = destination {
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
        let picker = makePanel()
        guard await picker.beginSheetModal(for: window) == .OK else { return nil }
        return picker.url?.standardizedFileURL.resolvingSymlinksInPath()
    }
}
