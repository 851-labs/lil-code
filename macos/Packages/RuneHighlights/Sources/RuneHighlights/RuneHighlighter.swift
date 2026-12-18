import Darwin
import Foundation

/// A named Pierre capture in the original string's UTF-16 coordinates.
public struct RuneToken: Equatable, Sendable {
    public let range: NSRange
    public let name: String
}

public enum RuneError: Error, Equatable {
    case libraryUnavailable
    case incompatibleLibrary
    case sourceTooLarge
    case lexerFailed
    case invalidOutput
}

/// Reuse on a serial worker. Every scan is independent, including a scan of
/// an unfinished fence. There is no runtime download or executable fallback.
public final class RuneHighlighter {
    public static let libraryName = "libRuneHighlights.dylib"
    public static let maximumSourceBytes = 1 << 20

    private let library: NativeLibrary
    private let context: OpaquePointer
    private let lock = NSLock()

    /// Only load the embedded Frameworks payload in an app bundle. Resolve links
    /// so the default initializer cannot follow a path out of that directory.
    public convenience init() throws {
        let app = Bundle.main.bundleURL.resolvingSymlinksInPath()
        guard app.pathExtension == "app" else { throw RuneError.libraryUnavailable }
        let file = app.appendingPathComponent("Contents/Frameworks").appendingPathComponent(Self.libraryName)
        guard file.resolvingSymlinksInPath().path == file.path else { throw RuneError.libraryUnavailable }
        try self.init(libraryURL: file)
    }

    /// For a trusted, explicitly selected benchmark build. Never derive the URL
    /// from document data. No environment variable is consulted by this library.
    public init(libraryURL: URL) throws {
        let native = try NativeLibrary(url: libraryURL)
        guard let context = native.create() else { throw RuneError.lexerFailed }
        self.library = native
        self.context = context
    }

    deinit { library.destroy(context) }

    /// Unknown and plain-text languages have no spans. Do not reuse the output
    /// for a different revision, even if the new string is canonically equivalent.
    public func highlight(_ source: String, language: String) throws -> [RuneToken] {
        guard !source.isEmpty, !language.isEmpty, language.utf8.count <= 256 else { return [] }
        guard source.utf8.count <= Self.maximumSourceBytes else { throw RuneError.sourceTooLarge }
        var source = source
        var language = language
        return try lock.withLock {
            try source.withUTF8 { bytes in
                try language.withUTF8 { tag in
                    var records: UnsafePointer<UInt32>?
                    let count = library.lex(
                        context, bytes.baseAddress, bytes.count, tag.baseAddress, tag.count, &records)
                    guard count >= 0 else { throw RuneError.lexerFailed }
                    if count == 0 { return [] }
                    guard count <= bytes.count, let records else { throw RuneError.invalidOutput }
                    // The native context owns these words. Finish copying before
                    // releasing the lock or starting another scan.
                    let words = UnsafeBufferPointer(start: records, count: count * 3)
                    return try Self.tokens(bytes: bytes, words: words, names: library.names)
                }
            }
        }
    }

    /// Single forward scan of valid Swift UTF-8. Offset boundaries can be
    /// between scalars of one grapheme but must never split a scalar.
    static func tokens(bytes: UnsafeBufferPointer<UInt8>, words: UnsafeBufferPointer<UInt32>, names: [String])
        throws -> [RuneToken]
    {
        guard words.count.isMultiple(of: 3), words.count / 3 <= bytes.count else { throw RuneError.invalidOutput }
        var cursor = 0
        var utf16 = 0
        @inline(__always) func advance(to end: Int) throws -> Int {
            guard end >= cursor, end <= bytes.count,
                end == bytes.count || (bytes[end] & 0xc0) != 0x80
            else { throw RuneError.invalidOutput }
            while cursor < end {
                let byte = bytes[cursor]
                if byte < 0x80 || byte >= 0xc0 { utf16 += byte >= 0xf0 ? 2 : 1 }
                cursor += 1
            }
            return utf16
        }
        var result = [RuneToken]()
        result.reserveCapacity(words.count / 3)
        for index in stride(from: 0, to: words.count, by: 3) {
            let kind = Int(words[index + 2])
            guard kind > 0, kind < names.count else { throw RuneError.invalidOutput }
            let start = try advance(to: Int(words[index]))
            let end = try advance(to: Int(words[index + 1]))
            guard end > start else { throw RuneError.invalidOutput }
            result.append(RuneToken(range: NSRange(location: start, length: end - start), name: names[kind]))
        }
        return result
    }
}

// The four versioned functions have matching extern "C" signatures in Native/src/lib.rs.
// In particular, usize/isize and Swift Int have the same width on the supported Macs.
private final class NativeLibrary {
    typealias Create = @convention(c) () -> OpaquePointer?
    typealias Destroy = @convention(c) (OpaquePointer) -> Void
    typealias Name = @convention(c) (Int, UnsafeMutablePointer<Int>) -> UnsafePointer<UInt8>?
    typealias Lex =
        @convention(c) (
            OpaquePointer, UnsafePointer<UInt8>?, Int, UnsafePointer<UInt8>?, Int,
            UnsafeMutablePointer<UnsafePointer<UInt32>?>
        ) -> Int

    let handle: UnsafeMutableRawPointer
    let create: Create
    let destroy: Destroy
    let lex: Lex
    let names: [String]

    init(url: URL) throws {
        guard url.isFileURL, url.host?.isEmpty != false, url.lastPathComponent == RuneHighlighter.libraryName,
            !url.path.utf8.contains(0), url.path.hasPrefix("/"),
            let handle = dlopen(url.path, RTLD_NOW | RTLD_LOCAL | RTLD_FIRST)
        else { throw RuneError.libraryUnavailable }
        do {
            func resolve<T>(_ symbol: String, as type: T.Type) throws -> T {
                guard let pointer = dlsym(handle, "lil_rune_v1_" + symbol) else {
                    throw RuneError.incompatibleLibrary
                }
                return unsafeBitCast(pointer, to: type)
            }
            create = try resolve("create", as: Create.self)
            destroy = try resolve("destroy", as: Destroy.self)
            lex = try resolve("highlight", as: Lex.self)
            let name = try resolve("name", as: Name.self)
            var table = [String]()
            // Rune stores the token number as a u8. Read its table once per lexer.
            for kind in 0...255 {
                var length = 0
                guard let pointer = name(kind, &length) else { break }
                guard (1...128).contains(length),
                    let capture = String(
                        bytes: UnsafeBufferPointer(start: pointer, count: length), encoding: .utf8)
                else { throw RuneError.incompatibleLibrary }
                table.append(capture)
            }
            guard table.first == "none", table.contains("keyword") else { throw RuneError.incompatibleLibrary }
            self.names = table
            self.handle = handle
        } catch {
            dlclose(handle)
            throw error
        }
    }

    deinit { dlclose(handle) }
}
