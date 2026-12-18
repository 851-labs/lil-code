import Foundation
import MarkdownBlocks
import SwiftMarkdown

private func same(_ a: String?, _ b: String?) -> Bool {
    switch (a, b) {
    case (nil, nil): true
    case let (a?, b?): a.utf8.elementsEqual(b.utf8)
    default: false
    }
}

private func same(_ a: MarkdownBlocks.MarkdownCell.Alignment, _ b: SwiftMarkdown.MarkdownCell.Alignment) -> Bool {
    switch (a, b) {
    case (.left, .left), (.right, .right), (.center, .center), (.unspecified, .unspecified): true
    default: false
    }
}

private func same(_ a: MarkdownBlocks.MarkdownBlock.Kind, _ b: SwiftMarkdown.MarkdownBlock.Kind) -> Bool {
    switch (a, b) {
    case (.paragraph, .paragraph), (.thematicBreak, .thematicBreak): true
    case let (.heading(x), .heading(y)): x == y
    case let (.code(l, i), .code(m, j)): same(l, m) && same(i, j)
    case let (.tableRow(h, cells), .tableRow(k, others)):
        h == k && cells.count == others.count && zip(cells, others).allSatisfy {
            $0.range == $1.range && same($0.alignment, $1.alignment)
        }
    default: false
    }
}

private func same(_ a: MarkdownBlocks.MarkdownInline.Kind, _ b: SwiftMarkdown.MarkdownInline.Kind) -> Bool {
    switch (a, b) {
    case (.code, .code), (.emphasis, .emphasis), (.strong, .strong), (.strikethrough, .strikethrough): true
    case let (.link(a), .link(b)): same(a, b)
    default: false
    }
}

/// Returns the first difference. Swift String equality alone accepts different UTF-16 layouts.
public func difference(_ a: MarkdownBlocks.MarkdownDocument, _ b: SwiftMarkdown.MarkdownDocument) -> String? {
    guard a.text.utf8.elementsEqual(b.text.utf8) else { return "text" }
    guard a.blocks.count == b.blocks.count else { return "block-count" }
    for (block, other) in zip(a.blocks, b.blocks) {
        guard block.range == other.range else { return "block-range" }
        guard same(block.kind, other.kind) else { return "block-kind" }
        guard block.listDepth == other.listDepth, block.quoteDepth == other.quoteDepth,
            same(block.listMarker, other.listMarker), block.taskChecked == other.taskChecked
        else { return "container" }
    }
    guard a.inlines.count == b.inlines.count else { return "inline-count" }
    for (span, other) in zip(a.inlines, b.inlines) {
        guard span.range == other.range else { return "inline-range" }
        guard same(span.kind, other.kind) else { return "inline-kind" }
    }
    return nil
}

public func hasValidRanges(_ doc: SwiftMarkdown.MarkdownDocument) -> Bool {
    let units = Array(doc.text.utf16)
    func boundary(_ position: Int) -> Bool {
        position == units.count || !UTF16.isTrailSurrogate(units[position])
    }
    func valid(_ r: NSRange) -> Bool {
        r.location >= 0 && r.length >= 0 && r.location <= units.count && r.length <= units.count - r.location
            && boundary(r.location) && boundary(NSMaxRange(r))
    }
    var end = -1
    for block in doc.blocks {
        guard valid(block.range), block.range.location == end + 1 else { return false }
        end = NSMaxRange(block.range)
        if case .tableRow(_, let cells) = block.kind {
            var start = block.range.location
            for cell in cells {
                guard valid(cell.range), cell.range.location == start else { return false }
                start = NSMaxRange(cell.range) + 1
            }
            guard start == end + 1 else { return false }
        }
    }
    return (doc.blocks.isEmpty ? units.isEmpty : units.count == end) && doc.inlines.allSatisfy { valid($0.range) }
}
