import Darwin
import Foundation

/// Only nonsecret launch choices and the server's confirmed bindings belong
/// here. Service credentials and provider login material stay out of this file.
struct LocalSettings: Codable {
    let selection: LocalSelection
    let deviceID: String
    let projectID: String
    let accountID: String
    let folder: FileIdentity
    let tool: FileIdentity
}

extension LocalSetup {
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
            let data = try? file.read(upToCount: 65_537), data.count <= 65_536,
            let settings = try? JSONDecoder().decode(LocalSettings.self, from: data)
        else { throw LocalSetupError.settingsUnavailable }
        return settings
    }

    func save(_ settings: LocalSettings) throws {
        guard settingsURL.isFileURL else { throw LocalSetupError.settingsUnavailable }
        do {
            let manager = FileManager.default
            try manager.createDirectory(
                at: settingsURL.deletingLastPathComponent(), withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700])
            try JSONEncoder().encode(settings).write(to: settingsURL, options: .atomic)
            try manager.setAttributes([.posixPermissions: 0o600], ofItemAtPath: settingsURL.path)
        } catch {
            throw LocalSetupError.settingsUnavailable
        }
    }
}
