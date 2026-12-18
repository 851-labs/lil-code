// Benchmark-only direct host for Pierre 0.7.0. No browser or external script.
// Adapted from Pierre highlighter.js (Apache-2.0). See V2/NOTICES.md.
import CryptoKit
import Foundation
import JavaScriptCore

struct WasmToken: Equatable {
    let range: NSRange
    let name: String
}

enum WasmFailure: Error {
    case sourceTooLarge, invalidModule, runtime, invalidRecord
}

/// Single-threaded benchmark host. Only the verified package is executable.
/// JavaScriptCore is a separate comparison and is never linked by the Swift port.
final class WasmHighlights {
    private struct Catalog: Decodable {
        let aliases: [String: UInt8]
        let tokens: [String]
    }

    private let catalog: Catalog
    private let context: JSContext
    private let stage: JSObjectRef
    private let run: JSObjectRef
    private let lock = NSLock()
    private let start = 86016

    init(directory: URL) throws {
        let data = try Data(contentsOf: directory.appendingPathComponent("highlights.wasm"))
        let hash = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        guard hash == "522209e3b15305ec34483a671a7b6771f3597460aff473048b64dd7377f0c4d4",
            let context = JSContext(), let ref = context.jsGlobalContextRef,
            let input = JSObjectMakeTypedArray(ref, kJSTypedArrayTypeUint8Array, data.count, nil),
            let ptr = JSObjectGetTypedArrayBytesPtr(ref, input, nil)
        else { throw WasmFailure.invalidModule }
        data.copyBytes(to: ptr.assumingMemoryBound(to: UInt8.self), count: data.count)
        context.setObject(JSValue(jsValueRef: input, in: context), forKeyedSubscript: "payload" as NSString)
        self.context = context
        let tags = try Data(contentsOf: directory.appendingPathComponent("catalog.json"))
        catalog = try JSONDecoder().decode(Catalog.self, from: tags)
        guard catalog.tokens.count == 75, Set(catalog.aliases.values).count == 187,
            let built = context.evaluateScript(Self.host), built.toBool(),
            let stage = context.evaluateScript("stage")?.jsValueRef,
            let run = context.evaluateScript("run")?.jsValueRef
        else { throw WasmFailure.runtime }
        self.stage = stage
        self.run = run
    }

    private static let host = #"""
    const mod = new WebAssembly.Module(payload)
    payload = null
    const skip = () => 0
    let view
    const startRE = /^\p{ID_Start}$/u, continueRE = /^[\u200C\u200D\p{ID_Continue}]$/u
    function identifier(p, len, re) {
        const b = memory()
        let c = b[p] & (127 >> len)
        for (let i = 1; i < len; ++i) c = (c << 6) | (b[p+i] & 63)
        return c <= 0x10ffff && re.test(String.fromCodePoint(c)) ? 1 : 0
    }
    const api = new WebAssembly.Instance(mod, {env:{
        is_id_start: (p,n) => identifier(p,n,startRE),
        is_id_continue: (p,n) => identifier(p,n,continueRE),
        lex_line: skip, fence_language: skip, fence_lex: skip
    }}).exports
    function memory() {
        if (!view || !view.length) view = new Uint8Array(api.memory.buffer)
        return view
    }
    function stage(size) {
        const difference = size - memory().length
        if (difference > 0) api.memory.grow(Math.ceil(difference / 65536))
        return memory()
    }
    function run() {
        api.highlight()
        return memory()
    }
    // Mirror all six disabled aliases, including inside Markdown fences.
    function patch() {
        const table = new DataView(memory().buffer, 6976, 2698)
        let patched = 0
        for (let i = 0; i < 19; i++) {
            const end = table.getUint16((i+1)*2, true)
            for (let p = table.getUint16(i*2, true); p < end; p += i+1) {
                if ([9,80,105,143].includes(table.getUint8(p))) {
                    table.setUint8(p, 0)
                    ++patched
                }
            }
        }
        return patched === 6 && api.inputPtr.value === 86016
    }
    patch()
    """#

    // JSObjectGetTypedArrayBytesPtr promises a temporary pointer only until
    // the next JavaScriptCore call. The closures below never reenter JS.
    private func withBytes<T>(_ function: JSObjectRef, size: Int? = nil,
                              _ body: (UnsafeMutableRawBufferPointer) throws -> T) throws -> T {
        let ref = context.jsGlobalContextRef!
        var error: JSValueRef?
        var length = size.map { JSValueMakeNumber(ref, Double($0))! }
        guard let value = JSObjectCallAsFunction(ref, function, nil, size == nil ? 0 : 1, &length, &error),
            error == nil else { throw WasmFailure.runtime }
        let count = JSObjectGetTypedArrayByteLength(ref, value, &error)
        guard error == nil, count >= (size ?? 14),
            let address = JSObjectGetTypedArrayBytesPtr(ref, value, &error), error == nil
        else { throw WasmFailure.runtime }
        return try body(UnsafeMutableRawBufferPointer(start: address, count: count))
    }

    func highlight(_ source: String, language: String) throws -> [WasmToken] {
        var result = [WasmToken]()
        try appendNamed(source, language: language, offset: 0, to: &result)
        return result
    }

    func appendNamed(_ source: String, language: String, offset: Int, to tokens: inout [WasmToken]) throws {
        guard !source.isEmpty, !language.isEmpty, language.utf8.count <= 256 else { return }
        guard source.utf8.count <= 1 << 20 else { throw WasmFailure.sourceTooLarge }
        guard let id = languageID(language), id != 0 else { return }
        let units = source.utf16.count
        var source = source
        try lock.withLock {
            try source.withUTF8 { bytes in
                try withBytes(stage, size: start + bytes.count + 96) { memory in
                    memory[0] = id
                    memory[1] = 3
                    memory.storeBytes(of: UInt32(bytes.count), toByteOffset: 2, as: UInt32.self)
                    memory.baseAddress!.advanced(by: start).copyMemory(from: bytes.baseAddress!, byteCount: bytes.count)
                    memory[start + bytes.count] = 0
                }
                try withBytes(run) { memory in
                    let position = Int(memory.loadUnaligned(fromByteOffset: 6, as: UInt32.self))
                    let size = Int(memory.loadUnaligned(fromByteOffset: 10, as: UInt32.self))
                    guard position + size <= memory.count, size % 8 == 0, size / 8 <= bytes.count * 2 + 1
                    else { throw WasmFailure.invalidRecord }
                    tokens.reserveCapacity(tokens.count + size / 8)
                    // Mode 3 emits line markers for LF and CRLF. A bare CR
                    // can remain inside a token and needs a separate split.
                    let checkCR = bytes.contains(13)
                    var unit = 0, byte = 0
                    for p in stride(from: position, to: position + size, by: 8) {
                        let limit = min(units, Int(memory.loadUnaligned(fromByteOffset: p, as: UInt32.self)))
                        let kind = Int(memory.loadUnaligned(fromByteOffset: p + 4, as: UInt32.self))
                        let typed = kind > 0 && kind < catalog.tokens.count
                        var left = unit
                        if !checkCR { unit = max(limit, unit) }
                        while byte < bytes.count && unit < limit {
                            let c = bytes[byte]
                            if c == 10 || c == 13 {
                                if typed && unit > left {
                                    tokens.append(WasmToken(range: NSRange(location: left + offset, length: unit - left),
                                                            name: catalog.tokens[kind]))
                                }
                                left = unit + 1
                            }
                            byte += c < 128 ? 1 : c < 224 ? 2 : c < 240 ? 3 : 4
                            unit += c < 240 ? 1 : 2
                        }
                        if typed && unit > left {
                            tokens.append(WasmToken(range: NSRange(location: left + offset, length: unit - left),
                                                    name: catalog.tokens[kind]))
                        }
                    }
                }
            }
        }
    }

    private func languageID(_ language: String) -> UInt8? {
        if language.utf8.allSatisfy({ $0 < 128 }), let id = catalog.aliases[language] { return id }
        guard let tag = language.utf8.split(maxSplits: 1, whereSeparator: {
            $0 == 32 || $0 == 9 || $0 == 10 || $0 == 12 || $0 == 13
        }).first, tag.allSatisfy({ $0 < 128 }) else { return nil }
        return catalog.aliases[String(decoding: tag, as: UTF8.self).lowercased()]
    }
}
