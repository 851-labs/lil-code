import Darwin
import Foundation

/// Hold the directory descriptor throughout a read-modify-rename operation.
/// A checked path must not become an unchecked path between those steps.
final class DraftFolder {
    typealias Failure = DraftStore.Failure
    static let limit = 64 << 20
    private let directory: Int32

    init(_ url: URL) throws {
        guard url.isFileURL, url.host == nil || url.host == "", url.pathComponents.first == "/",
            url.pathComponents.count > 1
        else { throw Failure.unsafeStorage }
        var components = Array(url.pathComponents.dropFirst())
        // macOS exposes these fixed system aliases in temporary file URLs.
        if components.first == "var" || components.first == "tmp" { components.insert("private", at: 0) }
        let flags = O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_DIRECTORY
        var parent = open("/", flags)
        guard parent >= 0 else { throw Failure.unavailable }
        do {
            for (index, name) in components.enumerated() {
                guard name != ".", name != "..", !name.utf8.contains(0), !name.contains("/") else {
                    throw Failure.unsafeStorage
                }
                var next = openat(parent, name, flags)
                if next < 0, errno == ENOENT {
                    guard mkdirat(parent, name, 0o700) == 0 || errno == EEXIST else { throw Failure.unavailable }
                    next = openat(parent, name, flags)
                }
                guard next >= 0 else { throw Failure.unsafeStorage }
                close(parent)
                parent = next
                var info = stat()
                guard fstat(next, &info) == 0 else { throw Failure.unavailable }
                if index == components.count - 1 {
                    guard info.st_uid == geteuid(), info.st_mode & 0o7777 == 0o700 else {
                        throw Failure.unsafeStorage
                    }
                } else {
                    guard info.st_uid == 0 || info.st_uid == geteuid(),
                        info.st_mode & 0o022 == 0 || info.st_mode & S_ISVTX != 0
                    else { throw Failure.unsafeStorage }
                }
            }
            guard flock(parent, LOCK_EX | LOCK_NB) == 0 else { throw Failure.unavailable }
            directory = parent
        } catch {
            close(parent)
            throw error
        }
    }

    deinit { close(directory) }

    func read(_ name: String) throws -> Data? {
        let fd = openat(directory, name, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else {
            if errno == ENOENT { return nil }
            throw Failure.unsafeStorage
        }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? handle.close() }
        let size = try checkedSize(of: fd)
        guard size <= Self.limit else { throw Failure.tooLarge }
        guard let bytes = try handle.read(upToCount: size + 1), bytes.count == size else { throw Failure.corrupt }
        return bytes
    }

    func replace(_ name: String, bytes: Data) throws {
        let temporary = ".\(UUID().uuidString).tmp"
        let fd = openat(directory, temporary, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC | O_NOFOLLOW, 0o600)
        guard fd >= 0 else { throw Failure.unavailable }
        do {
            let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
            _ = try checkedSize(of: fd)
            try handle.write(contentsOf: bytes)
            try handle.synchronize()
            try handle.close()
            guard renameat(directory, temporary, directory, name) == 0 else { throw Failure.unavailable }
        } catch {
            unlinkat(directory, temporary, 0)
            throw error
        }
    }

    func synchronize() throws {
        guard fsync(directory) == 0 else { throw Failure.unavailable }
    }

    private func checkedSize(of fd: Int32) throws -> Int {
        var info = stat()
        guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_nlink == 1,
            info.st_uid == geteuid(), info.st_mode & 0o7777 == 0o600, info.st_size >= 0
        else { throw Failure.unsafeStorage }
        return Int(info.st_size)
    }
}
