import CoreFoundation
import Darwin
import Foundation
import MisoClient

/// Finder launches usually have only the system PATH. Do not start a shell,
/// load startup files or run candidates to discover provider installations.
struct ProviderSearch {
    let home: URL
    let root: URL
    let path: String

    init(
        home: URL = .homeDirectory, root: URL = URL(filePath: "/"),
        path: String = ProcessInfo.processInfo.environment["PATH"] ?? ""
    ) {
        self.home = home
        self.root = root
        self.path = path
    }

    func detect() -> [LocalProvider: URL] {
        let directories = [
            home.appending(path: ".local/bin"), root.appending(path: "opt/homebrew/bin"),
            root.appending(path: "usr/local/bin"), home.appending(path: ".cargo/bin"),
        ]
        var candidates = Dictionary(
            uniqueKeysWithValues: LocalProvider.allCases.map { provider in
                (provider, directories.map { $0.appending(path: provider.rawValue) })
            })
        candidates[.opencode]?.append(home.appending(path: ".opencode/bin/opencode"))
        for folder in [root, home] {
            candidates[.codex]?.append(folder.appending(path: "Applications/Codex.app/Contents/Resources/codex"))
            candidates[.codex]?.append(
                folder.appending(
                    path: "Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex"
                ))
        }
        for directory in path.split(separator: ":") where directory.hasPrefix("/") {
            let folder = URL(filePath: String(directory))
            for provider in LocalProvider.allCases {
                candidates[provider]?.append(folder.appending(path: provider.rawValue))
            }
        }
        return candidates.compactMapValues { urls in
            for url in urls {
                guard !Task.isCancelled else { return nil }
                if FileIdentity.executable(url) != nil { return url }
            }
            return nil
        }
    }
}

/// The server checks ownership and mode before launch and pins project trust
/// to a directory's device and inode. Remember the same identity on reopen.
struct FileIdentity: Codable, Equatable {
    let device: dev_t
    let inode: ino_t

    private init(_ attributes: stat) {
        device = attributes.st_dev
        inode = attributes.st_ino
    }

    static func executable(_ url: URL) -> Self? {
        var info = stat()
        guard local(url), stat(url.path, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
            info.st_uid == geteuid() || info.st_uid == 0, info.st_mode & 0o022 == 0,
            FileManager.default.isExecutableFile(atPath: url.path),
            let archs = CFBundleCopyExecutableArchitecturesForURL(url as CFURL) as? [cpu_type_t],
            archs.contains(CPU_TYPE_ARM64)
        else { return nil }
        return Self(info)
    }

    static func project(_ url: URL) throws -> (path: String, identity: Self) {
        // Foundation may abbreviate /private/tmp to /tmp. Use the same
        // canonical spelling as project.register and project.list.
        guard local(url), let resolved = realpath(url.path, nil) else { throw LocalSetupError.invalidProject }
        defer { free(resolved) }
        var info = stat()
        guard let path = String(validatingCString: resolved), path != "/",
            stat(path, &info) == 0, info.st_mode & S_IFMT == S_IFDIR,
            access(path, R_OK | X_OK) == 0
        else { throw LocalSetupError.invalidProject }
        let protected = [
            ".git", ".svn", ".hg", ".ssh", ".gnupg", ".aws", ".kube", ".codex", ".claude",
            ".opencode", ".miso", ".lil-code", "keychains",
        ]
        let home = URL.homeDirectory.path
        guard path != home, !home.hasPrefix(path + "/"),
            !path.split(separator: "/").contains(where: { protected.contains($0.lowercased()) })
        else { throw LocalSetupError.invalidProject }
        return (path, Self(info))
    }

    private static func local(_ url: URL) -> Bool {
        url.isFileURL && url.host == nil && url.user == nil && url.password == nil
            && url.query == nil && url.fragment == nil && url.path.hasPrefix("/") && !url.path.utf8.contains(0)
    }
}
