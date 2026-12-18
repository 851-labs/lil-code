// Arithmetic and byte-lane operations used by the generated Pierre lexers.

private enum ArithmeticFailure: Error {
    case zeroDivisor
}

@inline(__always)
func checked_div(_ a: Int32, _ b: Int32) throws -> Int32 {
    guard b != 0 else { throw ArithmeticFailure.zeroDivisor }
    return Int32(bitPattern: UInt32(bitPattern: a) / UInt32(bitPattern: b))
}

@inline(__always)
func checked_rem(_ a: Int32, _ b: Int32) throws -> Int32 {
    guard b != 0 else { throw ArithmeticFailure.zeroDivisor }
    return Int32(bitPattern: UInt32(bitPattern: a) % UInt32(bitPattern: b))
}

@inline(__always)
func rotateLeft(_ a: Int32, _ count: Int32) -> Int32 {
    (a &<< count) | Int32(bitPattern: UInt32(bitPattern: a) &>> (0 &- count))
}

@inline(__always)
func rotateLeft(_ a: Int64, _ count: Int64) -> Int64 {
    (a &<< count) | Int64(bitPattern: UInt64(bitPattern: a) &>> (0 &- count))
}

@inline(__always)
func laneBytes(_ mask: SIMDMask<SIMD16<Int8>>) -> SIMD16<UInt8> {
    SIMD16<UInt8>.zero.replacing(with: .max, where: mask)
}

@inline(__always)
func signedGreater(_ a: SIMD16<UInt8>, _ b: SIMD16<UInt8>) -> SIMD16<UInt8> {
    laneBytes(SIMD16<Int8>(truncatingIfNeeded: a) .> SIMD16<Int8>(truncatingIfNeeded: b))
}

@inline(__always)
func bitmask(_ a: SIMD16<UInt8>) -> Int32 {
    // On little-endian Apple silicon each byte's high bit is 8 positions
    // from its neighbor. Multiplication by bits 0,7,...,49 gathers the
    // high bits of bytes 0...7 in order into result bits 56...63.
    let halves = unsafeBitCast(a, to: SIMD2<UInt64>.self)
    let lo = ((halves[0] & 0x8080808080808080) &* 0x0002040810204081) >> 56
    let hi = ((halves[1] & 0x8080808080808080) &* 0x0002040810204081) >> 56
    return Int32(truncatingIfNeeded: lo | hi << 8)
}
