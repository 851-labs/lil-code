// Checked accessors adapted from the one-shot Swift experiment and Rune rt.rs.
// Copyright 2026 Anomaly. See Licenses/NOTICES.md.
extension LexingState {
    @inline(__always) private func checked(_ address: Int32, _ offset: Int, _ size: Int) throws -> Int {
        // Only nonnegative, constant UInt32 offsets from the generated code.
        let start = Int(UInt32(bitPattern: address)) + offset
        guard start >= 0, start + size <= mem.count else { throw HighlightError.invalidOutput }
        return start
    }

    func copy(_ dst: Int32, _ src: Int32, _ length: Int32) throws {
        let n = Int(UInt32(bitPattern: length))
        let d = try checked(dst, 0, n)
        let s = try checked(src, 0, n)
        // Raw pointer copy permits overlap.
        mem.baseAddress!.advanced(by: d).copyMemory(from: mem.baseAddress!.advanced(by: s), byteCount: n)
    }

    func fill(_ dst: Int32, _ value: Int32, _ length: Int32) throws {
        let n = Int(UInt32(bitPattern: length))
        let d = try checked(dst, 0, n)
        mem.baseAddress!.advanced(by: d).initializeMemory(
            as: UInt8.self, repeating: UInt8(truncatingIfNeeded: value), count: n)
    }

    // macOS targets are little endian.
    @inline(__always) func ld8u(_ a: Int32, _ off: Int) throws -> Int32 {
        Int32(mem.loadUnaligned(fromByteOffset: try checked(a, off, 1), as: UInt8.self))
    }
    @inline(__always) func st8(_ a: Int32, _ off: Int, _ value: Int32) throws {
        mem.storeBytes(of: UInt8(truncatingIfNeeded: value), toByteOffset: try checked(a, off, 1), as: UInt8.self)
    }
    @inline(__always) func ld16u(_ a: Int32, _ off: Int) throws -> Int32 {
        Int32(mem.loadUnaligned(fromByteOffset: try checked(a, off, 2), as: UInt16.self))
    }
    @inline(__always) func st16(_ a: Int32, _ off: Int, _ value: Int32) throws {
        mem.storeBytes(of: UInt16(truncatingIfNeeded: value), toByteOffset: try checked(a, off, 2), as: UInt16.self)
    }
    @inline(__always) func ld16s(_ a: Int32, _ off: Int) throws -> Int32 {
        Int32(mem.loadUnaligned(fromByteOffset: try checked(a, off, 2), as: Int16.self))
    }
    @inline(__always) func ld32(_ a: Int32, _ off: Int) throws -> Int32 {
        mem.loadUnaligned(fromByteOffset: try checked(a, off, 4), as: Int32.self)
    }
    @inline(__always) func st32(_ a: Int32, _ off: Int, _ value: Int32) throws {
        mem.storeBytes(of: value, toByteOffset: try checked(a, off, 4), as: Int32.self)
    }
    @inline(__always) func ld64(_ a: Int32, _ off: Int) throws -> Int64 {
        mem.loadUnaligned(fromByteOffset: try checked(a, off, 8), as: Int64.self)
    }
    @inline(__always) func st64(_ a: Int32, _ off: Int, _ value: Int64) throws {
        mem.storeBytes(of: value, toByteOffset: try checked(a, off, 8), as: Int64.self)
    }
    @inline(__always) func ld128(_ a: Int32, _ off: Int) throws -> SIMD16<UInt8> {
        mem.loadUnaligned(fromByteOffset: try checked(a, off, 16), as: SIMD16<UInt8>.self)
    }
    @inline(__always) func st128(_ a: Int32, _ off: Int, _ value: SIMD16<UInt8>) throws {
        mem.storeBytes(of: value, toByteOffset: try checked(a, off, 16), as: SIMD16<UInt8>.self)
    }
}
