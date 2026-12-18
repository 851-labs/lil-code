// The pinned Pierre module uses 32-bit addresses and little-endian words.
// See https://webassembly.github.io/spec/core/syntax/instructions.html#memory-instructions
#if !_endian(little) || !(arch(arm64) || arch(x86_64))
#error("The native lexer requires a 64-bit little-endian Mac.")
#endif

// Only types for which every possible byte pattern is a value.
protocol LexerWord: BitwiseCopyable {}
extension UInt8: LexerWord {}
extension UInt16: LexerWord {}
extension Int16: LexerWord {}
extension Int32: LexerWord {}
extension Int64: LexerWord {}
extension SIMD16: LexerWord where Scalar == UInt8 {}

// This noncopyable value owns the allocation. Keep the length alongside
// its start so bounds checks never need to subtract two pointers.
struct LexerStorage: ~Copyable {
    private let start: UnsafeMutableRawPointer?
    let count: Int

    // Track the physical part of the current logical input. If a lexer
    // sets a larger logical limit, retain the distinction on a failed read.
    private(set) var readable: UInt32 = 0

    mutating func setEnd(_ limit: Int32) {
        readable = min(UInt32(bitPattern: limit), UInt32(clamping: count))
    }

    init(count: Int = 0) {
        precondition(count >= 0)
        self.count = count
        start = count > 0 ? .allocate(byteCount: count, alignment: 16) : nil
    }

    var bytes: UnsafeMutableRawBufferPointer {
        UnsafeMutableRawBufferPointer(start: start, count: count)
    }

    deinit { start?.deallocate() }
}

extension LexingState {
    // Widen both operands before addition. The effective address has up
    // to 33 bits. Adding even the largest UInt32 count still fits
    // in a 64-bit Int, so no intermediate result can wrap.
    @inline(__always)
    private func index(_ base: Int32, plus offset: UInt32 = 0, width: Int) throws -> Int {
        let position = Int(UInt32(bitPattern: base)) + Int(offset)
        guard position + width <= storage.count else { throw HighlightError.invalidOutput }
        return position
    }

    @inline(__always)
    func load<T: LexerWord>(_ type: T.Type, at base: Int32, offset: UInt32 = 0) throws -> T {
        let i = try index(base, plus: offset, width: MemoryLayout<T>.size)
        return mem.loadUnaligned(fromByteOffset: i, as: type)
    }

    @inline(__always)
    func store<T: LexerWord>(_ value: T, at base: Int32, offset: UInt32 = 0) throws {
        let i = try index(base, plus: offset, width: MemoryLayout<T>.size)
        mem.storeBytes(of: value, toByteOffset: i, as: T.self)
    }

    func moveBytes(from source: Int32, to destination: Int32, count: Int32) throws {
        let size = Int(UInt32(bitPattern: count))
        let read = try index(source, width: size)
        let write = try index(destination, width: size)
        // Both ranges must be valid even for a zero-length move. Swift's
        // raw buffer copy supports overlap in either direction.
        let input = UnsafeRawBufferPointer(rebasing: mem[read..<(read + size)])
        let output = UnsafeMutableRawBufferPointer(rebasing: mem[write..<(write + size)])
        output.copyMemory(from: input)
    }

    func fillBytes(at destination: Int32, with byte: UInt8, count: Int32) throws {
        let size = Int(UInt32(bitPattern: count))
        let start = try index(destination, width: size)
        let output = UnsafeMutableRawBufferPointer(rebasing: mem[start..<(start + size)])
        output.initializeMemory(as: UInt8.self, repeating: byte)
    }
}
