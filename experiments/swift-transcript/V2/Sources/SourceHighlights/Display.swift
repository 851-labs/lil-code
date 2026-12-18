/// Index the only bytes that disturb a straight UTF-8 to UTF-16 offset
/// mapping. Each bit marks one CR, LF or multibyte scalar lead byte.
struct Events {
    let source: UnsafeBufferPointer<UInt8>
    var block = -16
    var mask: Int32 = 0

    @inline(__always)
    mutating func next() -> Int {
        while mask == 0 {
            block += 16
            if block + 16 <= source.count {
                typealias Bytes = SIMD16<UInt8>
                let x = UnsafeRawPointer(source.baseAddress!).loadUnaligned(fromByteOffset: block, as: Bytes.self)
                let lines = laneBytes(x .== Bytes(repeating: 10)) | laneBytes(x .== Bytes(repeating: 13))
                let leads = laneBytes(x .>= Bytes(repeating: 192))
                mask = bitmask(lines | leads)
            } else {
                if block >= source.count { return source.count }
                for i in block..<source.count {
                    let b = source[i]
                    if b == 10 || b == 13 || b >= 192 { mask |= 1 << (i - block) }
                }
                if mask == 0 { return source.count }
            }
        }
        let byte = block + mask.trailingZeroBitCount
        mask &= mask &- 1
        return byte
    }
}

// A typed run may split on every transition out of CR or LF. Count
// these in blocks, carrying the last lane over to the next block. One
// long run of blank lines can add at most one span.
func lineTransitions(_ source: UnsafeBufferPointer<UInt8>) -> Int {
    typealias Bytes = SIMD16<UInt8>
    var start = 0, total = 0
    var previous: Int32 = 0
    while start + 16 <= source.count {
        let x = UnsafeRawPointer(source.baseAddress!).loadUnaligned(fromByteOffset: start, as: Bytes.self)
        let mask = bitmask(laneBytes(x .== Bytes(repeating: 10)) | laneBytes(x .== Bytes(repeating: 13)))
        let starts = (mask << 1 | previous) & ~mask & 0xffff
        total += starts.nonzeroBitCount
        previous = mask >> 15
        start += 16
    }
    for i in start..<source.count {
        let b = source[i]
        let line: Int32 = b == 10 || b == 13 ? 1 : 0
        total += Int(previous & ~line)
        previous = line
    }
    return total
}

extension LexingState {
    // Specialize once for compact spans and once for stored names. Every
    // consumed scalar gives one unit, or two for a supplementary scalar.
    // Round split-scalar ends forward as in Pierre's cumulative lead count.
    func convert<T>(_ bytes: UnsafeBufferPointer<UInt8>, into output: inout [T],
                    make: (Int, Int, Int) -> T) {
        guard count > 0, count > 1 || runs[0] >> 24 != 0 else { return }
        // Reserve room for line splits before appending. Otherwise just
        // one extra span can force a second copy of a large named array.
        // When joining many fences, grow geometrically between reserves.
        let added = count + (bytes.count >= 128 ? lineTransitions(bytes) : 0)
        let needed = output.count + added
        if needed > output.capacity {
            output.reserveCapacity(max(needed, output.capacity + output.capacity / 2))
        }
        var events = Events(source: bytes)
        var next = events.next()
        var byte = 0, removed = 0, previousKind = 0, previousStart = 0
        for index in 0..<count {
            let word = runs[index]
            let end = min(bytes.count, Int(word & 0x00ff_ffff))
            guard end > byte else { continue }
            let kind = Int(word >> 24)
            let typed = kind > 0 && kind < tokens.count
            var start = byte - removed
            if typed && previousKind == kind {
                output.removeLast()
                start = previousStart
            }
            while next < end {
                let b = bytes[next]
                if b < 128 {
                    let unit = next - removed
                    if typed && unit > start { output.append(make(start, unit, kind)) }
                    start = unit + 1
                } else {
                    let width = b < 224 ? 2 : b < 240 ? 3 : 4
                    byte = next + width
                    removed += b < 224 ? 1 : 2
                }
                next = events.next()
            }
            byte = max(end, byte)
            let limit = byte - removed
            if typed && limit > start {
                output.append(make(start, limit, kind))
                previousKind = kind
                previousStart = start
            } else {
                previousKind = 0
            }
        }
    }
}
