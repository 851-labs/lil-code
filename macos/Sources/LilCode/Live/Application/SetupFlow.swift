import AppKit
import LilCodeClient
import LilCodeSDK

extension LiveApplication {
    func presentSetup(restoring: Bool) {
        guard !quitting, !safety.frozen else { return }
        if !restoring {
            showAccounts(in: frontID)
            return
        }
        if let panel {
            if presentWindows { panel.show(in: surface(setupWindowID)?.window) }
            return
        }
        guard opening == nil, windows.isEmpty, draftWindows.isEmpty else { return }
        let id = UUID()
        openingID = id
        opening = Task { [weak self, setup] in
            let saved = await Task.detached { Result { try setup.readSettings() } }.value
            guard let self, id == openingID, !Task.isCancelled, !quitting else { return }
            opening = nil
            let settings = try? saved.get()
            // Show names while the service is unavailable. Only SidebarReader
            // can put a project ID, path or conversation into the catalog.
            if catalog.deviceID == nil {
                catalog.pendingProjectNames = settings?.projects.map { $0.value.url.lastPathComponent } ?? []
            }
            if let selection = settings?.accounts.first?.value.selection {
                didGetStarted = true
                let draft = startDraft()
                connect(selection, restoring: true, in: draft.id)
            } else if didGetStarted || saved.failed || !catalog.pendingProjectNames.isEmpty {
                let draft = startDraft()
                if saved.failed {
                    draft.notice = WindowNotice("Check saved accounts in Settings", .setup)
                    draft.render(catalog)
                }
                discoverTools()
            } else {
                let welcome = LocalSetupPanel(
                    detected: [:], onGetStarted: { [weak self] in self?.getStarted() },
                    onLoadAccounts: { _ in }, onConnect: { _ in },
                    onCancel: { [weak self] in self?.dismissSetup() })
                self.panel = welcome
                if presentWindows { welcome.show() }
            }
        }
    }

    private func getStarted() {
        guard let welcome = panel, welcome.showsWelcome, !quitting, !safety.frozen,
            draftWindows.isEmpty, windows.isEmpty
        else { return }
        didGetStarted = true
        panel = nil
        startDraft(welcome: welcome)
        discoverTools()
    }

    func discoverTools() {
        discovery?.cancel()
        discovery = Task { [weak self, detectProviders, setup] in
            let tools = await Task.detached { detectProviders() }.value
            guard let self, !quitting, !Task.isCancelled, !safety.frozen else { return }
            let owner = controller(ServiceLaunch(tools: tools))
            do {
                let reader = try await SidebarReader.open(owner)
                let choices = try await reader.read(setup)
                guard !Task.isCancelled, !quitting, service === owner else { return }
                updateCatalog(choices)
                for draft in draftWindows.values where draft.acceptsDiscoveryNotice {
                    guard draft.notice?.action == .reconnect else { continue }
                    draft.notice = nil
                    draft.render(choices)
                }
                observeSidebar(using: owner, reader: reader)
            } catch {
                guard !Task.isCancelled, !quitting, service === owner else { return }
                for draft in draftWindows.values where draft.acceptsDiscoveryNotice {
                    if case ServiceFailure.credentials = error {
                        draft.keychainBlocked(.discover, needsApproval: previewCredentials?.needsApproval == true)
                    } else {
                        draft.notice = WindowNotice("Couldn’t load harnesses · Retry", .reconnect)
                    }
                    draft.render(catalog)
                }
            }
        }
    }

    func showAccounts(in windowID: UUID?, provider: LocalProvider? = nil, apiBilling: Bool = false) {
        guard !quitting, !safety.frozen else { return }
        if let panel {
            if presentWindows { panel.show(in: surface(setupWindowID)?.window) }
            return
        }
        guard opening == nil else { return }
        let id = UUID()
        openingID = id
        setupWindowID = windowID
        opening = Task { [weak self, setup, detectProviders] in
            let (detected, saved) = await Task.detached {
                (detectProviders(), Result { try setup.saved() })
            }.value
            guard let self, id == openingID, !Task.isCancelled, !quitting else { return }
            opening = nil
            guard windowID == nil || surface(windowID) != nil else { return }
            let panel = LocalSetupPanel(
                detected: detected, selection: try? saved.get(), detectProviders: detectProviders,
                onLoadAccounts: { [weak self] in self?.loadAccounts($0) },
                onConnect: { [weak self] choice in self?.connect(choice) },
                onCancel: { [weak self] in self?.dismissSetup() })
            panel.onAddAccount = { [weak self] in self?.addAccount($0) }
            panel.onSignIn = { [weak self] choice in self?.beginSignIn(choice) }
            panel.onCancelSignIn = { [weak self] in self?.opening?.cancel() }
            self.panel = panel
            if let provider {
                panel.form.send(apiBilling && provider == .codex ? .apiBilling : .provider(provider))
            }
            if saved.failed { panel.showError("Review the account before reconnecting.") }
            if presentWindows { panel.show(in: surface(windowID)?.window) }
        }
    }

    func dismissSetup() {
        openingID = UUID()
        opening?.cancel()
        opening = nil
        if let id = setupWindowID, let draft = draftWindows[id] {
            draft.pending = nil
            draft.render(catalog)
        }
        panel?.close()
        panel = nil
        surface(setupWindowID)?.focus()
        setupWindowID = nil
        if windows.isEmpty && draftWindows.isEmpty, presentWindows { NSApp.terminate(nil) }
    }

    func controller(_ launch: ServiceLaunch) -> LocalService {
        if let service, service.launch == launch { return service }
        let current = makeService(launch)
        sidebarUpdates?.cancel()
        service = current
        return current
    }

    private func loadAccounts(_ launch: ServiceLaunch) {
        guard opening == nil, let provider = panel?.provider, !quitting, !safety.frozen else { return }
        let id = UUID()
        openingID = id
        opening = Task { [weak self, setup, service = controller(launch)] in
            do {
                let accounts = try await setup.keyAccounts(for: provider, using: service)
                guard let self, openingID == id, !Task.isCancelled, !quitting else { return }
                opening = nil
                panel?.showAccounts(accounts)
            } catch { await self?.failedSetup(error, id: id, action: .load) }
        }
    }

    func connect(
        _ selection: LocalSelection, restoring: Bool = false, in targetID: UUID? = nil,
        account: String? = nil, thread: String? = nil
    ) {
        guard opening == nil, !quitting, !safety.frozen else { return }
        let target = targetID ?? setupWindowID
        let initial = target.flatMap { draftWindows[$0] }
        guard target == nil || surface(target) != nil else { return }
        let addingInSettings = target.flatMap { windows[$0] } != nil
        let id = UUID()
        openingID = id
        panel?.setBusy("Connecting to \(selection.provider.title)…")
        initial?.pending = selection
        initial?.notice = nil
        initial?.render(catalog)
        opening = Task { [weak self, setup, store, service = controller(selection.launch)] in
            do {
                let workspace = try await setup.connect(
                    selection, using: service, restoring: restoring, projectID: initial?.project?.id,
                    primaryEditorID: initial?.isPrimary == true ? initial?.id : nil,
                    makeCurrent: !addingInSettings && initial?.isPrimary != false)
                let access = try await WorkspaceAccess.connect(workspace, service: service)
                guard account == nil || access.scope.accountID == account else { throw ServiceFailure.changed }
                if let thread { try await access.verifyConversation(thread) }
                guard let self, openingID == id, !Task.isCancelled, !quitting else { return }
                var saved = try await store.load(access.scope)
                let reader = try await SidebarReader.open(service)
                let choices = try await reader.read(setup)
                guard openingID == id, !Task.isCancelled, !quitting else { return }
                guard choices.deviceID == access.scope.deviceID else { throw ServiceFailure.changed }
                updateCatalog(choices)
                if let target, let existing = windows[target] {
                    // Adding an account in Settings never changes an open conversation.
                    if existing.access.scope.accountID == access.scope.accountID {
                        existing.showAccountNotice(nil)
                        reconnect(existing.access)
                    }
                } else {
                    // The first character can arrive before the saved account
                    // is verified. Keep the editor live while making a separate
                    // slot for its old input. Read the latest text in open().
                    if let initial, initial.isPrimary, let primary = workspace.primaryEditorID,
                        initial.hasInput, let prior = saved.first(where: { $0.id == primary }),
                        prior.fresh != SavedDraft()
                    {
                        guard windows[primary] == nil, draftWindows[initial.id] === initial
                        else { throw ServiceFailure.busy }
                        _ = try await store.adopt(SavedDraft(), replacing: prior, for: access.scope)
                        saved = try await store.load(access.scope)
                        guard openingID == id, !Task.isCancelled, !quitting else { return }
                    }
                    try open(
                        access, restoring: saved, initial: initial, thread: thread,
                        primaryEditorID: workspace.primaryEditorID)
                }
                observeSidebar(using: service, reader: reader)
                opening = nil
                panel?.close()
                panel = nil
                surface(target)?.focus()
                setupWindowID = nil
            } catch {
                guard let self, openingID == id, !Task.isCancelled, !quitting else { return }
                if panel == nil, let initial {
                    opening = nil
                    initial.pending = nil
                    guard draftWindows[initial.id] === initial else { return }
                    if case ServiceFailure.credentials = error {
                        repairs[initial.id] = nil
                        initial.keychainBlocked(
                            .connect(selection, restoring: restoring, account: account, thread: thread),
                            needsApproval: previewCredentials?.needsApproval == true)
                        initial.render(catalog)
                        initial.surface.focus()
                        return
                    }
                    accountFailed(error, selection: selection, in: initial.id)
                    observeSidebar(using: service)
                } else {
                    await failedSetup(error, id: id, action: .connect)
                }
            }
        }
    }

    private func addAccount(_ launch: ServiceLaunch) {
        guard opening == nil, let provider = panel?.provider, !quitting, !safety.frozen else { return }
        let id = UUID()
        openingID = id
        opening = Task { [weak self, service = controller(launch)] in
            do {
                let destination = try await service.prepareKeyAccount(for: provider)
                guard let self, openingID == id, !Task.isCancelled, !quitting else { return }
                opening = nil
                panel?.setBusy("Waiting for account confirmation…")
                panel?.askForKey(name: destination.name) { [weak self] key in
                    guard let self, openingID == id, !quitting, !safety.frozen else { return }
                    guard let key else {
                        loadAccounts(launch)
                        return
                    }
                    panel?.setBusy("Saving the account on the local server…")
                    opening = Task { [weak self] in
                        do {
                            _ = try await service.addKeyAccount(destination, key: key)
                            guard let self, openingID == id, !Task.isCancelled, !quitting else { return }
                            opening = nil
                            loadAccounts(launch)
                        } catch {
                            guard let self, openingID == id, !Task.isCancelled, !quitting else { return }
                            opening = nil
                            panel?.showError("Couldn’t confirm the save. Reload accounts before trying again.")
                        }
                    }
                }
            } catch { await self?.failedSetup(error, id: id, action: .add) }
        }
    }

    private func failedSetup(_ error: Error, id: UUID, action: LocalSetupPanel.KeychainAction) async {
        guard id == openingID, !Task.isCancelled, !quitting else { return }
        let owner = service
        let request = await owner?.setupStop(after: error)
        guard id == openingID, !Task.isCancelled, !quitting else { return }
        opening = nil
        if let id = setupWindowID, let draft = draftWindows[id] {
            draft.pending = nil
            draft.render(catalog)
        }
        if case ServiceFailure.credentials = error, let previewCredentials, previewCredentials.needsApproval {
            panel?.offerKeychainAccess(action, using: previewCredentials)
        } else if let owner, let request {
            panel?.offerStop(Self.reason(for: error)) { [weak self] in
                guard let self, openingID == id, self.service === owner else { return }
                stopForSetup(request, using: owner)
            }
        } else {
            switch error {
            case LocalSetupError.missingTool(let provider):
                panel?.showError(Self.reason(for: error), missingTool: provider)
            case LocalSetupError.signInRequired(let provider):
                panel?.showError(Self.reason(for: error), signIn: provider)
            case ServiceFailure.configurationMismatch, LocalSetupError.conversationAccessUnsupported:
                panel?.showError(
                    "Lil Code can’t verify this server for an idle stop. Ask its owner to stop it, then retry.")
            default: panel?.showError(Self.reason(for: error))
            }
        }
        if presentWindows { panel?.show(in: surface(setupWindowID)?.window) }
    }

    private func stopForSetup(_ request: LocalService.SetupStop, using owner: LocalService) {
        guard let panel, opening == nil, !quitting, !safety.frozen else { return }
        let id = UUID()
        let original = Set(windows.keys)
        openingID = id
        panel.beginStop()
        opening = Task { [weak self, weak panel] in
            guard let self, let panel else { return }
            let reason: String?
            do {
                reason = try await safety.stopForSetup(request, service: owner, windows: Array(windows.values)) {
                    self.openingID == id && self.panel === panel && !self.quitting
                        && self.closing.isEmpty && self.reconnecting.isEmpty && Set(self.windows.keys) == original
                }
            } catch { reason = Self.reason(for: error) }
            guard openingID == id, !Task.isCancelled, !quitting else { return }
            opening = nil
            if let reason {
                panel.showError(reason)
            } else {
                panel.stopped()
            }
        }
    }

    static func reason(for error: Error) -> String {
        switch error {
        case let failure as ServiceFailure: return failure.localizedDescription
        case let failure as LocalSetupError: return failure.localizedDescription
        case is DraftStore.Failure: return "Couldn’t verify saved drafts. Check local storage and retry."
        case LilCodeAPI.Failure.server(401, _, _), LilCodeAPI.Failure.server(403, _, _):
            return "The server denied this account. Review the account and its permissions."
        default: return "Couldn’t confirm the server or account. Check the local service and try again."
        }
    }
}

extension Result {
    fileprivate var failed: Bool {
        if case .failure = self { return true }
        return false
    }
}
