// Benchmark-only adapter for the fixed Pierre 0.7.0 payload. The host
// implements the linear memory protocol of highlighter.js. See V2/NOTICES.md.
import CryptoKit
import Foundation
import SourceHighlights
import WasmKit

enum ProbeError: Error {
    case invalidInput, badModule, invalidRecord, mismatch(String)
}

func sha256(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

private func identifier(_ store: Store, initial: Bool) -> WasmKit.Function {
    WasmKit.Function(store: store, parameters: [.i32, .i32], results: [.i32], raw: { caller, args, values in
        guard let memory = caller.instance?.exports[memory: "memory"] else { throw ProbeError.badModule }
        let p = UInt(args[0].i32), n = Int(args[1].i32)
        let good = try memory.withUnsafeBufferPointer(offset: p, count: n) { bytes -> Bool in
            guard (1...4).contains(n) else { return false }
            var cp = UInt32(bytes[0] & (127 >> n))
            for i in 1..<n { cp = (cp << 6) | UInt32(bytes[i] & 63) }
            guard let s = Unicode.Scalar(cp) else { return false }
            if initial { return s.properties.isIDStart }
            return cp == 0x200c || cp == 0x200d || s.properties.isIDContinue
        }
        values[0] = .i32(good ? 1 : 0)
    })
}

/// Single-threaded, exact fixture tags, LF only. Each input fits in the
/// existing guest memory before calling highlight. There is no JS host.
final class KitHost {
    private struct Catalog: Decodable {
        let aliases: [String: UInt8]
        let tokens: [String]
    }

    private let catalog: Catalog
    private let run: WasmKit.Function
    private let memory: Memory
    private let start = 86016

    init(directory: URL) throws {
        let wasm = try Data(contentsOf: directory.appendingPathComponent("highlights.wasm"))
        guard sha256(wasm) == "522209e3b15305ec34483a671a7b6771f3597460aff473048b64dd7377f0c4d4"
        else { throw ProbeError.badModule }
        let data = try Data(contentsOf: directory.appendingPathComponent("catalog.json"))
        catalog = try JSONDecoder().decode(Catalog.self, from: data)
        let store = Store(engine: Engine())
        var imports = Imports()
        imports.define(module: "env", name: "is_id_start", identifier(store, initial: true))
        imports.define(module: "env", name: "is_id_continue", identifier(store, initial: false))
        for (name, count) in [("fence_language", 2), ("fence_lex", 6), ("lex_line", 5)] {
            let skip = WasmKit.Function(store: store, parameters: Array(repeating: .i32, count: count),
                                        results: [.i32], raw: { _, _, results in results[0] = .i32(0) })
            imports.define(module: "env", name: name, skip)
        }
        let instance = try parseWasm(bytes: Array(wasm)).instantiate(store: store, imports: imports)
        guard let run = instance.exports[function: "highlight"],
              let memory = instance.exports[memory: "memory"] else { throw ProbeError.badModule }
        self.run = run
        self.memory = memory
        try memory.withUnsafeMutableBufferPointer(offset: 6976, count: 2698) { table in
            var patched = 0
            for length in 1...19 {
                let first = Int(table.loadUnaligned(fromByteOffset: (length - 1) * 2, as: UInt16.self))
                let last = Int(table.loadUnaligned(fromByteOffset: length * 2, as: UInt16.self))
                for p in stride(from: first, to: last, by: length) {
                    if [9, 80, 105, 143].contains(table[p]) {
                        table[p] = 0
                        patched += 1
                    }
                }
            }
            guard patched == 6 else { throw ProbeError.badModule }
        }
    }

    @inline(never)
    func highlight(_ source: String, language: String) throws -> [NamedHighlight] {
        guard let id = catalog.aliases[language], id > 0, !source.utf8.contains(13),
              source.utf8.count + start + 96 <= memory.byteCount else { throw ProbeError.invalidInput }
        var source = source
        try source.withUTF8 { bytes in
            try memory.withUnsafeMutableBufferPointer(offset: 0, count: memory.byteCount) { dest in
                dest[0] = id
                dest[1] = 3
                dest.storeBytes(of: UInt32(bytes.count), toByteOffset: 2, as: UInt32.self)
                if !bytes.isEmpty {
                    dest.baseAddress!.advanced(by: start).copyMemory(from: bytes.baseAddress!, byteCount: bytes.count)
                }
                dest[start + bytes.count] = 0
            }
        }
        _ = try run()
        let units = source.utf16.count
        return try memory.withUnsafeBufferPointer(offset: 0, count: memory.byteCount) { out in
            let position = Int(out.loadUnaligned(fromByteOffset: 6, as: UInt32.self))
            let size = Int(out.loadUnaligned(fromByteOffset: 10, as: UInt32.self))
            guard size % 8 == 0, position + size <= out.count, size / 8 <= 2 * source.utf8.count + 1
            else { throw ProbeError.invalidRecord }
            var result = [NamedHighlight]()
            result.reserveCapacity(size / 8)
            var left = 0
            for p in stride(from: position, to: position + size, by: 8) {
                let end = min(units, Int(out.loadUnaligned(fromByteOffset: p, as: UInt32.self)))
                let kind = Int(out.loadUnaligned(fromByteOffset: p + 4, as: UInt32.self))
                if end > left && kind > 0 && kind < catalog.tokens.count {
                    result.append(NamedHighlight(range: NSRange(location: left, length: end - left),
                                                 name: catalog.tokens[kind]))
                }
                left = max(left, end)
            }
            return result
        }
    }
}
