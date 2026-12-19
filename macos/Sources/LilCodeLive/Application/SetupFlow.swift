import AppKit
import Foundation
import LilCodeSDK

extension LiveApplication {
    func presentSetup(restoring: Bool) {
        guard !quitting, !safety.frozen else { return }
        if let panel {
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
                detected: detected, selection: selection,
                onLoadAccounts: { [weak self] in self?.loadAccounts($0) },
                onConnect: { [weak self] choice in self?.connect(choice, trusting: true) },
                onCancel: { [weak self] in self?.dismissSetup() })
            panel.onAddAccount = { [weak self] in self?.addAccount($0) }
            self.panel = panel
            if restoring, let selection {
                connect(selection, trusting: false)
            } else {
                if case .failure = saved { panel.showError("Review the project and account before reconnecting.") }
                if presentWindows { panel.show() }
            }
        }
    }

    private func dismissSetup() {
        openingID = UUID()
        opening?.cancel()
        opening = nil
        panel?.close()
        panel = nil
        if windows.isEmpty, presentWindows { NSApp.terminate(nil) }
    }

    private func controller(_ launch: ServiceLaunch) -> LocalService {
        if let service, service.launch == launch { return service }
        let current = makeService(launch)
        service = current
        return current
    }

    private func loadAccounts(_ launch: ServiceLaunch) {
        guard opening == nil, panel != nil, !quitting, !safety.frozen else { return }
        let id = UUID()
        openingID = id
        opening = Task { [weak self, setup, service = controller(launch)] in
            do {
                let accounts = try await setup.keyAccounts(using: service)
                guard let self, openingID == id, !Task.isCancelled, !quitting else { return }
                opening = nil
                panel?.showAccounts(accounts)
            } catch { self?.failedSetup(error, id: id) }
        }
    }

    func connect(_ selection: LocalSelection, trusting: Bool) {
        guard opening == nil, !quitting, !safety.frozen else { return }
        let id = UUID()
        openingID = id
        panel?.setBusy("Checking the local server and account…")
        opening = Task { [weak self, setup, store, service = controller(selection.launch)] in
            do {
                let workspace = try await setup.connect(selection, using: service, trustingProject: trusting)
                let access = try await WorkspaceAccess.connect(workspace, service: service)
                guard let self, openingID == id, !Task.isCancelled, !quitting else { return }
                let saved = try await store.load(access.scope)
                guard openingID == id, !Task.isCancelled, !quitting else { return }
                try open(access, restoring: saved)
                opening = nil
                panel?.close()
                panel = nil
            } catch { self?.failedSetup(error, id: id) }
        }
    }

    private func addAccount(_ launch: ServiceLaunch) {
        guard opening == nil, panel != nil, !quitting, !safety.frozen else { return }
        let id = UUID()
        openingID = id
        opening = Task { [weak self, service = controller(launch)] in
            do {
                let destination = try await service.prepareCodexAccount()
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
                            _ = try await service.addCodexAccount(destination, key: key)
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
            } catch { self?.failedSetup(error, id: id) }
        }
    }

    private func failedSetup(_ error: Error, id: UUID) {
        guard id == openingID, !Task.isCancelled, !quitting else { return }
        opening = nil
        panel?.showError(Self.reason(for: error))
        if presentWindows { panel?.show() }
    }

    static func reason(for error: Error) -> String {
        switch error {
        case let failure as ServiceFailure: return failure.localizedDescription
        case let failure as LocalSetupError: return failure.localizedDescription
        case is DraftStore.Failure: return "Couldn’t verify saved drafts. Check local storage and retry."
        case LilCodeAPI.Failure.server(401, _, _), LilCodeAPI.Failure.server(403, _, _):
            return "The server denied this account. Check the project and its access grant."
        default: return "Couldn’t confirm the server or account. Check the local service and try again."
        }
    }
}
