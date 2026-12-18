// Only the benchmark executable touches the C and Rust baseline engines.
import CMD4C
import Darwin
import Foundation
import RuneHighlights

enum Failure: Error {
    case parser, bridge, output(String), usage
}

/// Callback-only lower bound for the Mac parser, with exactly its dialect flags.
func md4c(_ source: String) throws -> Int {
    var parser = MD_PARSER()
    parser.flags = UInt32(
        MD_FLAG_NOHTMLSPANS | MD_FLAG_NOHTMLBLOCKS | MD_FLAG_TABLES | MD_FLAG_TASKLISTS | MD_FLAG_STRIKETHROUGH
            | MD_FLAG_PERMISSIVEURLAUTOLINKS | MD_FLAG_PERMISSIVEEMAILAUTOLINKS | MD_FLAG_PERMISSIVEWWWAUTOLINKS)
    parser.enter_block = { _, _, _ in 0 }
    parser.leave_block = { _, _, _ in 0 }
    parser.enter_span = { _, _, _ in 0 }
    parser.leave_span = { _, _, _ in 0 }
    parser.text = { _, _, _, _ in 0 }
    let status = source.withCString { md_parse($0, UInt32(source.utf8.count), &parser, nil) }
    guard status == 0 else { throw Failure.parser }
    return Int(status)
}

/// Stop after the pinned native bridge emits its packed UTF-8 triples.
final class PackedRune {
    typealias Create = @convention(c) () -> OpaquePointer?
    typealias Destroy = @convention(c) (OpaquePointer) -> Void
    typealias Lex = @convention(c) (
        OpaquePointer, UnsafePointer<UInt8>?, Int, UnsafePointer<UInt8>?, Int,
        UnsafeMutablePointer<UnsafePointer<UInt32>?>
    ) -> Int
    let handle: UnsafeMutableRawPointer
    let lexer: OpaquePointer
    let release: Destroy
    let lex: Lex

    init(_ url: URL) throws {
        guard url.isFileURL, url.path.hasPrefix("/"), url.lastPathComponent == RuneHighlighter.libraryName,
            let handle = dlopen(url.path, RTLD_NOW | RTLD_LOCAL | RTLD_FIRST)
        else { throw Failure.bridge }
        guard let create = dlsym(handle, "lil_rune_v1_create"),
            let destroy = dlsym(handle, "lil_rune_v1_destroy"),
            let highlight = dlsym(handle, "lil_rune_v1_highlight"),
            let lexer = unsafeBitCast(create, to: Create.self)()
        else {
            dlclose(handle)
            throw Failure.bridge
        }
        self.handle = handle
        self.lexer = lexer
        self.release = unsafeBitCast(destroy, to: Destroy.self)
        self.lex = unsafeBitCast(highlight, to: Lex.self)
    }

    deinit {
        release(lexer)
        dlclose(handle)
    }

    func count(_ source: String, _ language: String) throws -> Int {
        var text = source
        var tag = language
        return try text.withUTF8 { bytes in
            try tag.withUTF8 { name in
                var words: UnsafePointer<UInt32>?
                let result = lex(lexer, bytes.baseAddress, bytes.count, name.baseAddress, name.count, &words)
                guard result >= 0, result == 0 || words != nil else { throw Failure.bridge }
                return result
            }
        }
    }
}
