extension LexingState {
    // The compiler specializes this for compact spans and for stored NSRange
    // and String pairs. Scalar boundaries intentionally match the cumulative
    // count of UTF-8 lead bytes in Pierre's output, even for a split scalar.
    func convert<T>(_ bytes: UnsafeBufferPointer<UInt8>, into output: inout [T],
                    make: (Int, Int, Int) -> T) {
        output.reserveCapacity(output.count + count)
        var byte = 0, unit = 0, previousKind = 0, previousStart = 0
        for index in 0..<count {
            let word = runs[index]
            let end = min(bytes.count, Int(word & 0x00ff_ffff))
            guard end > byte else { continue }
            let kind = Int(word >> 24)
            let typed = kind > 0 && kind < tokens.count
            var start = unit
            if typed && previousKind == kind {
                output.removeLast()
                start = previousStart
            }
            while byte < end {
                let b = bytes[byte]
                if b == 10 || b == 13 {
                    if typed && unit > start { output.append(make(start, unit, kind)) }
                    start = unit + 1
                }
                byte += b < 128 ? 1 : b < 224 ? 2 : b < 240 ? 3 : 4
                unit += b < 240 ? 1 : 2
            }
            if typed && unit > start {
                output.append(make(start, unit, kind))
                previousKind = kind
                previousStart = start
            } else {
                previousKind = 0
            }
        }
    }
}
