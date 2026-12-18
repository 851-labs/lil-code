import Foundation
import MarkdownBlocks

extension MarkdownDocument {
    /// Compare exact display code units as well as all block and inline
    /// metadata. Swift string equality alone normalizes composed characters.
    func sharedPrefix(with previous: MarkdownDocument) -> (blocks: Int, spans: Int) {
        let end = text.commonPrefix(with: previous.text, options: .literal).utf16.count
        var blockIndex = 0
        var spanIndex = 0
        for (block, old) in zip(blocks, previous.blocks) {
            let upper = NSMaxRange(block.range)
            guard block == old, upper <= end else { break }
            var next = spanIndex
            while next < inlines.count, inlines[next].range.location < upper {
                guard next < previous.inlines.count, inlines[next] == previous.inlines[next] else {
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
