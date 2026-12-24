import Darwin
import Foundation
import LilCodeClient

/// Keep the server's identity and its confirmed bindings together. A helper
/// restart can change the port and instance without changing these records.
struct LocalSettings: Codable, Equatable, Sendable {
    struct Account: Codable, Equatable, Sendable {
        let value: LocalAccount
        let tool: FileIdentity
    }

    struct Project: Codable, Equatable, Sendable {
        let value: LocalProject
        let folder: FileIdentity

        func verify() throws {
            guard let current = try? FileIdentity.project(value.url),
                current.path.utf8.elementsEqual(value.url.path.utf8), current.identity == folder
            else { throw LocalSetupError.trustRequired }
        }
    }

    let deviceID: String
    // A project can be used before Chats has ever had a draft archive.
    // Keep just the primary editor's identity here. Its text and permissions
    // are still read only from the matching, verified grant's draft archive.
    var primaryEditorID: UUID?
    // The most recently connected account opens first, without a project.
    var accounts = [Account]()
    var projects = [Project]()

    var isValid: Bool {
        guard !deviceID.isEmpty,
            Set(accounts.map(\.value.id)).count == accounts.count,
            Set(projects.map(\.value.id)).count == projects.count,
            Set(projects.map(\.value.url)).count == projects.count,
            projects.allSatisfy({ !$0.value.id.isEmpty && $0.value.url.isFileURL })
        else { return false }
        var subscriptions = Set<LocalProvider>()
        for record in accounts {
            let account = record.value
            let selection = account.selection
            guard !account.id.isEmpty, !account.name.isEmpty, selection.isValid,
                selection.isSubscription
                    ? subscriptions.insert(selection.provider).inserted : account.id == selection.keyAccountID
            else { return false }
        }
        return true
    }

    mutating func remember(_ account: LocalAccount, tool: FileIdentity, makeCurrent: Bool) throws {
        let choice = account.selection
        if let old = accounts.first(where: { $0.value.id == account.id })?.value.selection {
            guard old.provider == choice.provider, old.isSubscription == choice.isSubscription
            else { throw LocalSetupError.accountChanged }
        }
        // Each CLI has one active local login per provider. Key accounts
        // remain individually selectable regardless of the current login.
        let staysCurrent = accounts.first?.value.id == account.id
        accounts = accounts.compactMap { saved in
            let old = saved.value
            if old.id == account.id
                || (choice.isSubscription && old.selection.isSubscription
                    && old.selection.provider == choice.provider)
            {
                return nil
            }
            let retained = LocalAccount(
                id: old.id, name: old.name, selection: old.selection.sharingTools(with: choice.launch))
            return Account(value: retained, tool: saved.tool)
        }
        let record = Account(value: account, tool: tool)
        if makeCurrent || staysCurrent {
            accounts.insert(record, at: 0)
        } else {
            accounts.append(record)
        }
    }
}

extension LocalSetup {
    private static let settingsLock = NSLock()
    private static let maximumBytes = 65_536

    func readSettings() throws -> LocalSettings? {
        // A restore can select an executable. Never follow a redirected,
        // shared or oversized settings file to recover that decision.
        guard settingsURL.isFileURL else { throw LocalSetupError.settingsUnavailable }
        let descriptor = open(settingsURL.path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK)
        guard descriptor >= 0 else {
            if errno == ENOENT { return nil }
            throw LocalSetupError.settingsUnavailable
        }
        let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        var info = stat()
        guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
            info.st_uid == geteuid(), info.st_mode & 0o077 == 0,
            let data = try? file.read(upToCount: Self.maximumBytes + 1), data.count <= Self.maximumBytes,
            let settings = try? JSONDecoder().decode(LocalSettings.self, from: data), settings.isValid
        else { throw LocalSetupError.settingsUnavailable }
        return settings
    }

    /// Merge with the latest file under the lock so two windows completing
    /// separate connections cannot overwrite each other's accounts or projects.
    func updateSettings(deviceID: String, _ change: (inout LocalSettings) throws -> Void) throws {
        try Self.settingsLock.withLock {
            try Task.checkCancellation()
            let previous = try readSettings()
            var settings = previous ?? LocalSettings(deviceID: deviceID)
            guard deviceID == settings.deviceID else { throw ServiceFailure.changed }
            try change(&settings)
            guard settings.isValid else { throw LocalSetupError.settingsUnavailable }
            if settings != previous { try save(settings) }
        }
    }

    private func save(_ settings: LocalSettings) throws {
        do {
            let data = try JSONEncoder().encode(settings)
            guard data.count <= Self.maximumBytes else { throw LocalSetupError.settingsUnavailable }
            let directory = settingsURL.deletingLastPathComponent()
            let manager = FileManager.default
            try manager.createDirectory(
                at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            // Establish permissions before any account names or folder paths
            // become visible, including during an interrupted replacement.
            let temporary = directory.appending(path: ".\(UUID().uuidString)")
            let fd = open(temporary.path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0o600)
            guard fd >= 0 else { throw LocalSetupError.settingsUnavailable }
            defer { try? manager.removeItem(at: temporary) }
            let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
            try file.write(contentsOf: data)
            try file.close()
            guard rename(temporary.path, settingsURL.path) == 0 else { throw LocalSetupError.settingsUnavailable }
        } catch {
            throw LocalSetupError.settingsUnavailable
        }
    }
}
