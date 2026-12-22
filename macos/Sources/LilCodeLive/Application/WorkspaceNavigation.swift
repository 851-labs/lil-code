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
    var harnesses: [ConnectedState.Harness] = []
    var history: [LilCodeAPI.ThreadRecord] = []
    var deviceID: String?
}

extension LocalSetup {
    func catalog(on deviceID: String) async throws -> WorkspaceCatalog {
        guard let settings = try readSettings() else { return WorkspaceCatalog(deviceID: deviceID) }
        guard settings.deviceID == deviceID else {
            throw LocalSetupError.settingsUnavailable
        }
        return WorkspaceCatalog(
            accounts: settings.accounts.map {
                let account = $0.value
                return .init(
                    id: account.id, name: account.name, provider: account.selection.provider.title,
                    subscription: account.selection.isSubscription)
            },
            projects: settings.projects.map {
                .init(id: $0.value.id, name: $0.value.url.lastPathComponent, path: $0.value.url.path)
            }, deviceID: deviceID)
    }

    func selection(for accountID: String) async throws -> LocalSelection {
        guard let saved = try savedAccounts().first(where: { $0.id == accountID }) else {
            throw LocalSetupError.accountChanged
        }
        return saved.selection
    }
}

extension LiveApplication {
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
        if case .account(let id) = destination, let saved = catalog.accounts.first(where: { $0.id == id }),
            saved.needsConnection
        {
            repairAccount(saved, in: window.id)
            return
        }
        guard signingIn[id] == nil else { return }
        repairs[id] = nil
        window.locked = true
        switching[id] = Task { [self, window] in
            defer {
                switching.removeValue(forKey: id)
                window.locked = false
                if presentWindows && windows[id] === window { window.surface.focus() }
            }
            do {
                var accountID = original.scope.accountID
                var projectID = original.scope.projectID
                var registered = false
                var threadID: String?
                var connecting: LocalSelection?
                var changeHarness = false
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
                    changeHarness = true
                    accountID = selected
                case .connect(let choice):
                    changeHarness = true
                    connecting = choice
                case .project(let selected):
                    projectID = selected
                case .addProject:
                    guard let folder = await chooseProject(window.surface.window) else { return }
                    let selected = try FileIdentity.project(folder)
                    guard await confirmProject(window.surface.window, folder) else { return }
                    try Task.checkCancellation()
                    registered = true
                    projectID = try await setup.register(folder, using: original.service, confirmed: selected).id
                    updateCatalog(try await setup.catalog(on: original.scope.deviceID))
                }
                if !registered && connecting == nil && accountID == original.scope.accountID
                    && projectID == original.scope.projectID
                {
                    return
                }
                if changeHarness, window.drafts.value.selected == nil, window.drafts.value.fresh.requestID != nil {
                    report("Resolve the unconfirmed message before changing harnesses.")
                    return
                }
                try await window.drafts.flush()
                let selection: LocalSelection
                if let connecting {
                    selection = connecting
                } else {
                    selection = try await setup.selection(for: accountID)
                }
                let service = controller(selection.launch)
                let target = try await setup.connect(
                    selection, using: service, restoring: connecting == nil, projectID: projectID)
                let access = try await WorkspaceAccess.connect(target, service: service)
                guard connecting != nil || access.scope.accountID == accountID,
                    access.scope.projectID == projectID,
                    access.scope.deviceID == original.scope.deviceID
                else { throw ServiceFailure.changed }
                let choices = try await setup.catalog(on: original.scope.deviceID)
                var saved = try await store.load(access.scope).first { $0.id == id } ?? SavedWindow(id: id)
                if let threadID {
                    try await access.verifyConversation(threadID)
                    saved.selected = threadID
                }
                try Task.checkCancellation()
                guard windows[id] === window, !quitting, !safety.frozen, reconnecting[access.scope] == nil
                else { throw ServiceFailure.busy }
                let moving = changeHarness && window.drafts.value.selected == nil
                if changeHarness {
                    guard access.scope.projectBinding == original.scope.projectBinding else {
                        throw LocalSetupError.trustRequired
                    }
                    saved.selected = nil
                    if moving, access.scope != original.scope {
                        let fresh = window.drafts.value.fresh
                        guard saved.fresh == SavedDraft() || fresh == SavedDraft() else {
                            report(
                                "This account already has a draft here. Open it in a new window to keep both messages."
                            )
                            return
                        }
                        if fresh != SavedDraft() {
                            saved.fresh = fresh
                            // Persist the destination before retiring the previous
                            // copy. A failed write cannot consume unsent input.
                            try await store.save(saved, for: access.scope)
                            try await store.flush()
                            var source = window.drafts.value
                            source.fresh = SavedDraft()
                            try await store.save(source, for: original.scope)
                            try await store.flush()
                        }
                    }
                }
                let previous = window.feed
                let feed = windows.values.first { $0.access.scope == access.scope }?.feed ?? access.feed()
                try window.switchWorkspace(
                    access, feed: feed, saved: saved, store: store, movingFreshDraft: moving)
                updateCatalog(choices)
                observeSidebar(using: service)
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
    static func choose(in window: NSWindow) async -> URL? {
        let picker = NSOpenPanel()
        picker.canChooseDirectories = true
        picker.canChooseFiles = false
        picker.allowsMultipleSelection = false
        picker.message = "Choose a folder to add to the sidebar."
        picker.prompt = "Choose"
        guard await picker.beginSheetModal(for: window) == .OK else { return nil }
        return picker.url?.standardizedFileURL.resolvingSymlinksInPath()
    }

    static func confirm(in window: NSWindow, folder: URL) async -> Bool {
        let alert = NSAlert()
        alert.messageText = "Trust “\(folder.lastPathComponent)” as a project?"
        alert.informativeText =
            "\(folder.path)\n\nAdd only folders you trust. Your agent starts with no project access. Choose access in the composer before sending a message."
        alert.addButton(withTitle: "Trust and Add")
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        return await alert.beginSheetModal(for: window) == .alertFirstButtonReturn
    }
}
