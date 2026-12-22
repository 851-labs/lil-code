import AppKit
import Foundation
import LilCodeSDK

extension LiveApplication {
    func presentSetup(restoring: Bool) {
        guard !quitting, !safety.frozen else { return }
        if let panel {
            if let firstDraft, !firstDraft.suspended {
                if presentWindows { firstDraft.surface.window.makeKeyAndOrderFront(nil) }
                firstDraft.surface.focus()
                return
            }
            if presentWindows { panel.show() }
            return
        }
        guard opening == nil else { return }
        let id = UUID()
        openingID = id
        opening = Task { [weak self, setup, detectProviders] in
            let (detected, saved) = await Task.detached {
                (detectProviders(), Result { try setup.saved() })
            }.value
            guard let self, id == openingID, !Task.isCancelled, !quitting else { return }
            opening = nil
            let selection = try? saved.get()
            let panel = LocalSetupPanel(
                detected: detected, selection: selection, detectProviders: detectProviders,
                onLoadAccounts: { [weak self] in self?.loadAccounts($0) },
                onConnect: { [weak self] choice in self?.connect(choice) },
                onCancel: { [weak self] in self?.dismissSetup() })
            panel.onAddAccount = { [weak self] in self?.addAccount($0) }
            panel.onSignIn = { [weak self] choice in self?.beginSignIn(choice) }
            panel.onCancelSignIn = { [weak self] in self?.opening?.cancel() }
            panel.shouldDismiss = { [weak self] in self?.mayDiscardFirstDraft() ?? true }
            self.panel = panel
            if restoring, let selection {
                connect(selection, restoring: true)
            } else {
                if case .failure = saved { panel.showError("Review the account before reconnecting.") }
                if presentWindows { panel.show() }
            }
        }
    }

    func dismissSetup() {
        discardFirstDraft()
        openingID = UUID()
        opening?.cancel()
        opening = nil
        panel?.close()
        panel = nil
        if windows.isEmpty, presentWindows { NSApp.terminate(nil) }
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
            } catch { await self?.failedSetup(error, id: id) }
        }
    }

    func connect(_ selection: LocalSelection, restoring: Bool = false) {
        guard opening == nil, !quitting, !safety.frozen else { return }
        let id = UUID()
        openingID = id
        panel?.setBusy("Connecting to \(selection.provider.title)…")
        guard startFirstDraft(for: selection, restoring: restoring) else { return }
        opening = Task { [weak self, setup, store, service = controller(selection.launch)] in
            do {
                let workspace = try await setup.connect(selection, using: service, restoring: restoring)
                let access = try await WorkspaceAccess.connect(workspace, service: service)
                guard let self, openingID == id, !Task.isCancelled, !quitting else { return }
                let saved = try await store.load(access.scope)
                guard openingID == id, !Task.isCancelled, !quitting else { return }
                let choices = try await setup.catalog(on: access.scope.deviceID)
                guard openingID == id, !Task.isCancelled, !quitting else { return }
                updateCatalog(choices)
                try open(access, restoring: saved, initial: firstDraft?.surface)
                observeSidebar(using: service)
                firstDraft = nil
                opening = nil
                panel?.close()
                panel = nil
            } catch { await self?.failedSetup(error, id: id) }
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
            } catch { await self?.failedSetup(error, id: id) }
        }
    }

    private func failedSetup(_ error: Error, id: UUID) async {
        guard id == openingID, !Task.isCancelled, !quitting else { return }
        let owner = service
        let request = await owner?.setupStop(after: error)
        guard id == openingID, !Task.isCancelled, !quitting else { return }
        opening = nil
        firstDraft?.suspend()
        if let owner, let request {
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
        if presentWindows { panel?.show() }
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
