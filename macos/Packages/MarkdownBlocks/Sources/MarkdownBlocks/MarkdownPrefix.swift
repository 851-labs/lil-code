import Foundation

extension MarkdownDocument {
    /// Compare exact display code units as well as all block and inline
    /// metadata. Swift string equality alone normalizes composed characters.
    public func sharedPrefix(with previous: MarkdownDocument) -> (blocks: Int, spans: Int) {
        let end = sharedDisplayLength(text, previous.text)
        var blockIndex = 0
        var spanIndex = 0
        for (block, old) in zip(blocks, previous.blocks) {
            let upper = NSMaxRange(block.range)
            guard upper <= end, block == old else { break }
            if case .code(_, let info) = block.kind, case .code(_, let other) = old.kind,
                !info.utf8.elementsEqual(other.utf8)
            {
                break
            }
            var next = spanIndex
            while next < inlines.count, inlines[next].range.location < upper {
                guard next < previous.inlines.count, inlines[next] == previous.inlines[next] else {
                    return (blockIndex, spanIndex)
                }
                if case .link(let target) = inlines[next].kind,
                    case .link(let oldTarget) = previous.inlines[next].kind,
                    !target.utf8.elementsEqual(oldTarget.utf8)
                {
                    return (blockIndex, spanIndex)
                }
                next += 1
            }
            if next < previous.inlines.count, previous.inlines[next].range.location < upper { break }
            spanIndex = next
            blockIndex += 1
        }
        return (blockIndex, spanIndex)
    }
}

/// A growing fence can have hundreds of thousands of unchanged bytes.
/// Compare the two snapshots in place. The first different byte can sit
/// inside a scalar, so back up to its lead before translating to UTF-16.
private func sharedDisplayLength(_ text: String, _ previous: String) -> Int {
    var current = text
    var prior = previous
    let count = current.withUTF8 { a in
        prior.withUTF8 { b in
            let end = min(a.count, b.count)
            var i = 0
            while i < end && a[i] == b[i] { i += 1 }
            while i > 0 && i < a.count && a[i] & 0xc0 == 0x80 { i -= 1 }
            return i
        }
    }
    return current.utf8.index(current.startIndex, offsetBy: count).utf16Offset(in: current)
}
