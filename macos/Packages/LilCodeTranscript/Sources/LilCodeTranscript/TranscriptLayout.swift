import CoreGraphics
import Foundation

public struct TextPosition: Sendable, Equatable {
    public let id: String
    public let offset: Int

    public init(_ id: String, _ utf16Offset: Int) {
        self.id = id
        offset = utf16Offset
    }
}

public struct TranscriptSelection: Sendable, Equatable {
    public let start: TextPosition
    public let end: TextPosition

    public init(_ start: TextPosition, _ end: TextPosition) {
        self.start = start
        self.end = end
    }
}

struct ReadingAnchor: Equatable {
    let position: TextPosition
    let delta: CGFloat
    let ancestors: [String]
}

/// An index entry has cheap metrics but owns no glyphs, views or layers.
/// Offscreen rows keep their last known heights when the renderer recycles.
final class Row {
    let node: TranscriptBlock
    let ancestors: [String]
    let text: TextBody?
    var fragments: FragmentIndex?
    var height: CGFloat

    init(_ node: TranscriptBlock, ancestors: [String], customKinds: Set<String>) {
        self.node = node
        self.ancestors = ancestors
        switch node.body {
        case .text(let body): text = body
        case .custom(let attachment) where !customKinds.contains(attachment.kind):
            text = TextBody(text: attachment.fallback)
        default: text = nil
        }
        if let text {
            let index = FragmentIndex(text)
            fragments = index
            height = index.heights.total + text.top + text.bottom
        } else {
            switch node.body {
            case .image: height = 48
            case .custom: height = 44
            default: height = 32
            }
        }
    }

    var inset: CGFloat { 18 + CGFloat(min(ancestors.count, 5)) * 15 }
    func availableWidth(_ width: CGFloat) -> CGFloat { max(60, width - inset - 18) }

    func resetWidth() {
        guard let text, let count = fragments?.ranges.count else { return }
        fragments?.heights = HeightIndex(Array(repeating: text.lineHeight, count: count))
        height = CGFloat(count) * text.lineHeight + text.top + text.bottom
    }

    func relativeY(_ offset: Int) -> CGFloat {
        guard let text, let fragments else { return 0 }
        return text.top + fragments.heights.offset(fragments.page(containing: offset))
    }

    func anchor(at y: CGFloat) -> ReadingAnchor {
        var offset = 0
        if let text, let fragments {
            let index = min(fragments.heights.index(at: y - text.top), fragments.ranges.count - 1)
            offset = fragments.ranges[index].location
        }
        return ReadingAnchor(
            position: TextPosition(node.id, offset), delta: y - relativeY(offset), ancestors: ancestors)
    }
}

/// Separate index leaves allow a new reply revision to replace just its rows.
/// They are contiguous portions of one document, sharing one coordinate space,
/// scroll offset, selection, anchor and expansion set.
final class TranscriptLayout {
    enum Region: Int, CaseIterable { case history, reply, continuation }

    private struct Leaf {
        var roots: [TranscriptBlock] = []
        var rows: [Row] = []
        var positions: [String: Int] = [:]
        var heights = HeightIndex([])

        mutating func replaceTextSuffix(keeping count: Int, with blocks: [TranscriptBlock]) {
            precondition(rows.count == roots.count && count <= roots.count)
            for i in count..<rows.count { positions.removeValue(forKey: rows[i].node.id) }
            roots.removeSubrange(count...)
            rows.removeSubrange(count...)
            heights.truncate(to: count)
            for block in blocks {
                let row = Row(block, ancestors: [], customKinds: [])
                precondition(positions.updateValue(rows.count, forKey: block.id) == nil)
                roots.append(block)
                rows.append(row)
                heights.append(row.height)
            }
        }
    }

    struct Entry {
        let row: Row
        let y: CGFloat
        let ordinal: Int
        var end: CGFloat { y + row.height }
    }

    private var leaves = Region.allCases.map { _ in Leaf() }
    private var heights = HeightIndex(Region.allCases.map { _ in 0 })
    private let customKinds: Set<String>
    private(set) var expanded: Set<String>
    private(set) var width: CGFloat = 0
    private(set) var viewport: CGFloat = 0
    private(set) var top: CGFloat = 0
    private(set) var following = true
    var count: Int { leaves.reduce(0) { $0 + $1.rows.count } }
    var height: CGFloat { heights.total }
    var limit: CGFloat { max(0, height - viewport) }
    var replyStart: CGFloat { heights.offset(Region.reply.rawValue) }
    var replyEnd: CGFloat { heights.offset(Region.continuation.rawValue) }

    init(expanded: Set<String> = [], customKinds: Set<String> = []) {
        self.expanded = expanded
        self.customKinds = customKinds
    }

    func entry(_ id: String) -> Entry? {
        var preceding = 0
        for (i, leaf) in leaves.enumerated() {
            if let j = leaf.positions[id] {
                return Entry(
                    row: leaf.rows[j], y: heights.offset(i) + leaf.heights.offset(j), ordinal: preceding + j)
            }
            preceding += leaf.rows.count
        }
        return nil
    }

    func entry(at y: CGFloat) -> Entry? {
        let i = heights.index(at: y)
        guard i < leaves.count else { return nil }
        let base = heights.offset(i)
        let j = leaves[i].heights.index(at: y - base)
        guard j < leaves[i].rows.count else { return nil }
        let ordinal = leaves.prefix(i).reduce(j) { $0 + $1.rows.count }
        return Entry(row: leaves[i].rows[j], y: base + leaves[i].heights.offset(j), ordinal: ordinal)
    }

    func anchor() -> ReadingAnchor? {
        guard !following, let entry = entry(at: top) else { return nil }
        return entry.row.anchor(at: top - entry.y)
    }

    /// Geometry and state changes in one turn use the same content anchor.
    func preservingAnchor(_ mutate: () -> Void) {
        let saved = anchor()
        mutate()
        if following {
            top = limit
        } else if let saved, let entry = entry(saved.position.id) {
            top = clamp(entry.y + entry.row.relativeY(saved.position.offset) + saved.delta)
        } else if let saved, let parent = saved.ancestors.reversed().lazy.compactMap({ self.entry($0) }).first {
            top = clamp(parent.y)
        } else {
            top = clamp(top)
        }
    }

    private func clamp(_ value: CGFloat) -> CGFloat { min(max(0, value), limit) }

    func setSize(_ size: CGSize) {
        guard width != size.width || viewport != size.height else { return }
        preservingAnchor {
            viewport = size.height
            guard width != size.width else { return }
            width = size.width
            for i in leaves.indices {
                for row in leaves[i].rows { row.resetWidth() }
                leaves[i].heights = HeightIndex(leaves[i].rows.map(\.height))
                heights[i] = leaves[i].heights.total
            }
        }
    }

    func replyMatches(_ expected: [TranscriptBlock]) -> Bool {
        let leaf = leaves[Region.reply.rawValue]
        return leaf.rows.count == expected.count
            && zip(leaf.rows, expected).allSatisfy {
                $0.node.id == $1.id && $0.node.body == $1.body && $0.node.plain.utf8.elementsEqual($1.plain.utf8)
            }
    }

    // A consecutive pair of parsed Markdown snapshots has no tool
    // descendants. Its unchanged rows, mounts and offsets can stay in place.
    func replaceMarkdownSuffix(keeping count: Int, with blocks: [TranscriptBlock]) {
        preservingAnchor {
            let i = Region.reply.rawValue
            leaves[i].replaceTextSuffix(keeping: count, with: blocks)
            heights[i] = leaves[i].heights.total
        }
    }

    func replace(_ region: Region, with nodes: [TranscriptBlock]) {
        preservingAnchor { rebuild(region.rawValue, roots: nodes) }
    }

    private func rebuild(_ i: Int, roots: [TranscriptBlock]) {
        let prior = leaves[i]
        var next = Leaf(roots: roots)
        next.rows.reserveCapacity(roots.count)
        next.positions.reserveCapacity(roots.count)
        func append(_ nodes: [TranscriptBlock], ancestors: [String]) {
            for node in nodes {
                precondition(
                    next.positions.updateValue(next.rows.count, forKey: node.id) == nil, "Duplicate block ID")
                // Don't walk hidden descendants or reuse offsets across Unicode normalization changes.
                if let j = prior.positions[node.id], prior.rows[j].node.body == node.body,
                    prior.rows[j].node.plain.utf8.elementsEqual(node.plain.utf8),
                    prior.rows[j].node.children.isEmpty == node.children.isEmpty,
                    prior.rows[j].ancestors == ancestors
                {
                    next.rows.append(prior.rows[j])
                } else {
                    next.rows.append(Row(node, ancestors: ancestors, customKinds: customKinds))
                }
                if !node.children.isEmpty && expanded.contains(node.id) {
                    append(node.children, ancestors: ancestors + [node.id])
                }
            }
        }
        append(roots, ancestors: [])
        next.heights = HeightIndex(next.rows.map(\.height))
        leaves[i] = next
        heights[i] = next.heights.total
    }

    func toggle(_ id: String) {
        for i in leaves.indices {
            guard let j = leaves[i].positions[id], case .tool = leaves[i].rows[j].node.body else { continue }
            preservingAnchor {
                if !expanded.insert(id).inserted { expanded.remove(id) }
                rebuild(i, roots: leaves[i].roots)
            }
            return
        }
    }

    func didMeasure(_ row: Row, height: CGFloat) {
        guard row.height != height else { return }
        for i in leaves.indices {
            guard let j = leaves[i].positions[row.node.id], leaves[i].rows[j] === row else { continue }
            row.height = height
            leaves[i].heights[j] = height
            heights[i] = leaves[i].heights.total
            return
        }
    }

    func scroll(by delta: CGFloat) {
        top = clamp(top + delta)
        following = top == limit
    }

    func jump(_ position: TextPosition, offset: CGFloat = 0) {
        guard let entry = entry(position.id) else { return }
        top = clamp(entry.y + entry.row.relativeY(position.offset) - offset)
        following = false
    }

    func follow() {
        following = true
        top = limit
    }

    func ordered(_ selection: TranscriptSelection) -> (Entry, Int, Entry, Int)? {
        guard let a = entry(selection.start.id), let b = entry(selection.end.id) else { return nil }
        let start = min(max(0, selection.start.offset), a.row.node.plain.utf16.count)
        let end = min(max(0, selection.end.offset), b.row.node.plain.utf16.count)
        return (a.ordinal, start) <= (b.ordinal, end) ? (a, start, b, end) : (b, end, a, start)
    }

    /// Copy directly from content, including unmounted rows and fragments.
    func copy(_ selection: TranscriptSelection) -> String {
        guard let (start, lower, end, upper) = ordered(selection) else { return "" }
        var strings = [String]()
        var index = 0
        for leaf in leaves {
            let bottom = index + leaf.rows.count
            if start.ordinal < bottom && end.ordinal >= index {
                let from = max(0, start.ordinal - index)
                let through = min(leaf.rows.count - 1, end.ordinal - index)
                if from <= through {
                    for j in from...through {
                        let text = leaf.rows[j].node.plain as NSString
                        let a = index + j == start.ordinal ? lower : 0
                        let b = index + j == end.ordinal ? upper : text.length
                        let range = NSRange(location: a, length: b - a)
                        strings.append(
                            b == a ? "" : text.substring(with: text.rangeOfComposedCharacterSequences(for: range)))
                    }
                }
            }
            index = bottom
        }
        return strings.joined(separator: "\n")
    }
}
