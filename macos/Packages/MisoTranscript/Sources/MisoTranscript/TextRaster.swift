import CoreGraphics
import Foundation

/// A complete, immutable text row in the last visible strip. The old bitmap
/// belongs to its frame. A cache miss costs a normal draw, never an extra strip.
struct TextRaster {
    private weak var storage: (any TranscriptBitmapStorage)?
    private let offset: Int
    private let stride: Int
    private let scale: CGFloat
    private let hit: BlockHit
    private let lines: [LineHit]

    /// Only reuse whole pixel rows. A clipped fence can be many thousands
    /// of lines long and always goes through the fragment renderer.
    static func offset(
        for entry: TranscriptLayout.Entry, strip: CGRect, scale: CGFloat, stride: Int
    ) -> Int? {
        let y = (entry.y - strip.minY) * scale
        let height = entry.row.height * scale
        guard y >= 0, y.rounded() == y, height.rounded() == height,
            entry.y + entry.row.height <= strip.maxY
        else { return nil }
        return Int(y) * stride
    }

    init(
        storage: any TranscriptBitmapStorage, offset: Int, stride: Int, scale: CGFloat, hit: BlockHit,
        lines: ArraySlice<LineHit>
    ) {
        self.storage = storage
        self.offset = offset
        self.stride = stride
        self.scale = scale
        self.hit = hit
        self.lines = Array(lines)
    }

    /// This value lives on a mount, whose identity changes with the text,
    /// attributes, available width or theme. Keep the pixel grid and caret
    /// geometry together when measuring other blocks changes this row's y.
    func reuse(
        at entry: TranscriptLayout.Entry, destination: any TranscriptBitmapStorage, offset newOffset: Int,
        stride: Int, scale: CGFloat, paint: inout Painting
    ) -> Bool {
        let delta = entry.y - hit.rect.minY
        guard stride == self.stride, scale == self.scale, delta.rounded() == delta,
            entry.row.height == hit.rect.height, let storage, storage !== destination
        else { return false }
        let amount = Int(hit.rect.height * scale) * stride
        let source = storage.pixels
        let target = destination.pixels
        guard source.count >= offset + amount, target.count >= newOffset + amount,
            let old = source.baseAddress, let new = target.baseAddress, old != new
        else { return false }
        withExtendedLifetime(storage) {
            _ = memmove(new + newOffset, old + offset, amount)
        }
        paint.blocks.append(
            BlockHit(
                id: hit.id, rect: hit.rect.offsetBy(dx: 0, dy: delta), kind: hit.kind, title: hit.title,
                expandable: hit.expandable, expanded: hit.expanded))
        for line in lines {
            paint.lines.append(
                LineHit(
                    id: line.id, rect: line.rect.offsetBy(dx: 0, dy: delta),
                    range: line.range, text: line.text, stops: line.stops))
        }
        return true
    }
}
