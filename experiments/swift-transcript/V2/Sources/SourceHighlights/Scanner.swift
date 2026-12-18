// One-shot adaptation of Pierre's built-in lexer interface. See V2/NOTICES.md.
// Each noncopyable state uniquely owns its two allocations. No pointer
// escapes a scan and the public API only accesses the state under its mutex.
struct LexingState: ~Copyable, @unchecked Sendable {
    // The mutable input staging area includes the immutable keyword data and
    // per-language workspace described by this precise version of the module.
    var mem = UnsafeMutableRawBufferPointer(start: nil, count: 0)
    var g = Globals()
    var depth = 0
    var fuel = 0
    var runs = UnsafeMutableBufferPointer<UInt32>(start: nil, count: 0)
    var count = 0

    deinit {
        mem.deallocate()
        runs.deallocate()
    }

    mutating func scan(_ source: UnsafeBufferPointer<UInt8>, _ id: UInt8) throws {
        let start = Int(inputBase)
        let bytes = start + source.count + 96
        if bytes > mem.count {
            let capacity = max(131072, (bytes + 65535) & ~65535)
            mem.deallocate()
            mem = .allocate(byteCount: capacity, alignment: 16)
            mem.initializeMemory(as: UInt8.self, repeating: 0)
            initialMemory.withUnsafeBytes { mem.copyMemory(from: $0) }
        }
        let input = mem.baseAddress!.advanced(by: start)
        input.copyMemory(from: source.baseAddress!, byteCount: source.count)
        mem[start + source.count] = 0
        mem[0] = id
        mem[1] = 3
        try st32(0, 2, Int32(source.count))

        count = 0
        if runs.count < source.count / 3 {
            try reserve(source.count / 3)
        }
        fuel = (1 << 22) + 32 * mem.count
        g.g12 = inputBase
        g.g53 = inputBase
        g.g9 = 0
        g.g3 = 0
        try f15()
        g.g0 = inputBase
        g.g19 = inputBase + Int32(source.count)
        g.g1 = g.g19
        try dispatch(Int32(id))
    }

    @inline(__always) mutating func tick() throws {
        fuel &-= 1
        if fuel < 0 { throw HighlightError.exhausted }
    }

    // Each run stores a UTF-8 end and kind in one aligned word. Keep the
    // count separately so that merging whitespace only updates one word.
    private mutating func reserve(_ minimum: Int) throws {
        let capacity = max(64, minimum, runs.count * 2)
        guard capacity <= 1 << 21 else { throw HighlightError.exhausted }
        let next = UnsafeMutableBufferPointer<UInt32>.allocate(capacity: capacity)
        if count > 0 { next.baseAddress!.initialize(from: runs.baseAddress!, count: count) }
        runs.deallocate()
        runs = next
    }

    @inline(__always)
    mutating func emit(_ kind: Int32, _ start: Int32, _ end: Int32) throws {
        try tick()
        guard UInt32(bitPattern: start) < UInt32(bitPattern: end) else { return }
        let high = UInt32(truncatingIfNeeded: kind) << 24
        let offset = UInt32(bitPattern: end &- inputBase)
        guard offset < 1 << 24, UInt32(bitPattern: kind) <= 255 else { throw HighlightError.invalidOutput }
        if count > 0 && runs[count - 1] & 0xff00_0000 == high {
            runs[count - 1] = offset | high
        } else {
            if count == runs.count { try reserve(count + 1) }
            runs[count] = offset | high
            count += 1
        }
    }

    @inline(__always)
    mutating func extend(_ start: Int32, _ end: Int32) throws {
        try tick()
        guard UInt32(bitPattern: start) < UInt32(bitPattern: end) else { return }
        if count == 0 { return try emit(0, start, end) }
        let offset = UInt32(bitPattern: end &- inputBase)
        guard offset < 1 << 24 else { throw HighlightError.invalidOutput }
        runs[count - 1] = runs[count - 1] & 0xff00_0000 | offset
    }

    @inline(__always)
    mutating func peek(_ at: Int32) throws -> Int32 {
        try tick()
        if UInt32(bitPattern: at) >= UInt32(bitPattern: g.g1) { return 0 }
        return try ld8u(at, 0)
    }

    // Pierre scans letters, digits, underscore, non-ASCII bytes and one
    // language-specific extra byte. A lane reduction locates the first stop.
    @inline(__always)
    mutating func scanIdentifier(_ extra: Int32) throws {
        try tick()
        var position = g.g0
        let limit = g.g1
        guard UInt32(bitPattern: position) < UInt32(bitPattern: limit) else { return }
        let lanes = SIMD16<UInt8>(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15)
        repeat {
            try tick()
            let x = try ld128(position, 0)
            let letter = ((x | 32) &- 97) .<= 25
            let digit = (x &- 48) .<= 9
            let extraByte = x .== UInt8(truncatingIfNeeded: extra)
            let allowed = letter .| digit .| (x .== 95) .| extraByte .| (x .>= 128)
            let stop = lanes.replacing(with: 16, where: allowed).min()
            position &+= Int32(stop)
            if stop < 16 { break }
        } while UInt32(bitPattern: position) < UInt32(bitPattern: limit)
        g.g0 = min(position, limit)
    }

    private func scalar(_ address: Int32, _ length: Int32) -> Int? {
        let p = Int(UInt32(bitPattern: address))
        guard (1...4).contains(length), p + Int(length) <= mem.count else { return nil }
        let lead = Int(mem[p])
        if length == 1 { return lead < 128 ? lead : nil }
        let width = lead < 194 ? 0 : lead < 224 ? 2 : lead < 240 ? 3 : lead <= 244 ? 4 : 0
        guard width == length else { return nil }
        var cp = lead & (127 >> width)
        for i in 1..<width {
            let b = Int(mem[p + i])
            guard b & 192 == 128 else { return nil }
            cp = (cp << 6) | (b & 63)
        }
        guard (width < 3 || cp >= 0x800), (width < 4 || cp >= 0x10000),
            cp <= 0x10ffff, !(0xd800...0xdfff).contains(cp) else { return nil }
        return cp
    }

    func is_id_start(_ ptr: Int32, _ length: Int32) -> Int32 {
        guard let cp = scalar(ptr, length) else { return 0 }
        return Int32(identifierFlags(cp) & 1)
    }

    func is_id_continue(_ ptr: Int32, _ length: Int32) -> Int32 {
        guard let cp = scalar(ptr, length) else { return 0 }
        return cp == 0x200c || cp == 0x200d || identifierFlags(cp) & 2 != 0 ? 1 : 0
    }
}
