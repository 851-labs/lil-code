import Foundation
import MarkdownBlocks

/// Identities belong to the transcript, never to a view or to its visible index.
/// Use a different namespace for every reply. Children retain their identities
/// while their parent is closed.
public struct TranscriptBlock: Sendable, Equatable {
    public let id: String
    let body: Body
    let children: [TranscriptBlock]

    enum Body: Sendable, Equatable {
        case text(TextBody)
        case tool(String)
        case image(String)
        case custom(Attachment)
    }

    private init(_ id: String, _ body: Body, children: [TranscriptBlock] = []) {
        self.id = id
        self.body = body
        self.children = children
    }

    public static func tool(_ id: String, title: String, children: [TranscriptBlock]) -> Self {
        Self(id, .tool(title), children: children)
    }

    public static func image(_ id: String, description: String) -> Self {
        Self(id, .image(description))
    }

    public static func custom(_ id: String, attachment: Attachment) -> Self {
        Self(id, .custom(attachment))
    }

    public static func paragraph(_ id: String, _ text: String) -> Self {
        Self(id, .text(TextBody(text: text)))
    }

    public static func markdown(_ namespace: String, source: String) -> [Self] {
        markdown(namespace, document: MarkdownParser.parse(source), firstBlock: 0, firstSpan: 0)
    }

    static func markdown(_ namespace: String, document: MarkdownDocument, firstBlock: Int, firstSpan: Int)
        -> [Self]
    {
        // Convert each ordered UTF-16 block to one native string. Both
        // the page index and SourceHighlights can then borrow its UTF-8.
        // A range may start between combining scalars in a grapheme.
        let units = document.text.utf16
        var cursor = units.startIndex
        var offset = 0
        var span = firstSpan
        return document.blocks.indices.dropFirst(firstBlock).map { ordinal in
            let block = document.blocks[ordinal]
            let start = units.index(cursor, offsetBy: block.range.location - offset)
            cursor = units.index(start, offsetBy: block.range.length)
            offset = NSMaxRange(block.range)
            var body = TextBody(text: String(decoding: document.text.utf8[start..<cursor], as: UTF8.self))
            switch block.kind {
            case .heading(let level): body.kind = .heading(level)
            case .code(let language, _): body.kind = .code(language ?? "")
            case .tableRow(let header, _): body.kind = .table(header)
            case .thematicBreak: body.kind = .rule
            case .paragraph: break
            }
            body.quoteDepth = block.quoteDepth
            body.listDepth = block.listDepth
            body.marker = block.taskChecked.map { $0 ? "☑" : "☐" } ?? block.listMarker
            while span < document.inlines.count {
                let run = document.inlines[span]
                guard run.range.location < NSMaxRange(block.range) else { break }
                span += 1
                guard run.range.location >= block.range.location, NSMaxRange(run.range) <= NSMaxRange(block.range)
                else { continue }
                let range = NSRange(location: run.range.location - block.range.location, length: run.range.length)
                body.styles.append(.init(range: range, kind: run.kind))
            }
            return Self("\(namespace)/\(ordinal)", .text(body))
        }
    }

    var plain: String {
        switch body {
        case .text(let body): body.text
        case .image(let title), .tool(let title): title
        case .custom(let attachment): attachment.fallback
        }
    }
}

/// A trusted host can register an in-process renderer for a kind. Unknown
/// payloads always have a readable, selectable plain-text representation.
public struct Attachment: Equatable, Sendable {
    public let kind: String
    public let fallback: String
    public let fields: [String: String]

    public init(kind: String, fallback: String, fields: [String: String] = [:]) {
        self.kind = kind
        self.fallback = fallback
        self.fields = fields
    }
}

struct TextBody: Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        case body
        case heading(Int)
        case code(String)
        case table(Bool)
        case rule
    }
    struct Style: Equatable, Sendable {
        let range: NSRange
        let kind: MarkdownInline.Kind
    }
    let text: String
    var kind: Kind = .body
    var styles: [Style] = []
    var quoteDepth = 0
    var listDepth = 0
    var marker: String?

    var lineHeight: CGFloat {
        switch kind {
        case .heading(let level): level <= 2 ? 28 : 24
        case .code: 19
        case .rule: 1
        default: 21
        }
    }

    var code: String? {
        if case .code(let language) = kind { return language }
        return nil
    }
    var leading: CGFloat {
        CGFloat(min(4, quoteDepth)) * 14 + CGFloat(min(listDepth, 5)) * 18 + (code == nil ? 0 : 12)
    }
    var top: CGFloat { code == nil ? 4 : 12 }
    var bottom: CGFloat { code == nil ? 5 : 14 }
}

/// At ingestion retain UTF-16 ranges and cheap height estimates, never a
/// typesetter or glyph runs. Pages also bound a single enormous unbroken line.
struct FragmentIndex {
    let ranges: [NSRange]
    var heights: HeightIndex

    init(_ body: TextBody) {
        var parts: [NSRange] = []
        let text = body.text as NSString
        func append(_ start: Int, _ end: Int) {
            var lower = start
            while end - lower > 384 {
                let boundary = text.rangeOfComposedCharacterSequence(at: lower + 383)
                var upper = NSMaxRange(boundary)
                if upper < end {
                    let space = text.range(
                        of: " ", options: .backwards, range: NSRange(location: upper - 64, length: 64))
                    if space.location != NSNotFound { upper = NSMaxRange(space) }
                }
                parts.append(NSRange(location: lower, length: upper - lower))
                lower = upper
            }
            if lower < end || start == end { parts.append(NSRange(location: lower, length: end - lower)) }
        }
        var lower = 0
        var offset = 0
        // Keep the line index in the same UTF-16 coordinates as highlighting
        // and selection. Each UTF-8 lead contributes one unit, or two for a
        // supplementary scalar. Only LF separates logical lines.
        var source = body.text
        source.withUTF8 { bytes in
            for byte in bytes {
                if byte == 10 {
                    append(lower, offset)
                    lower = offset + 1
                }
                if byte < 0x80 || byte >= 0xc0 { offset += byte >= 0xf0 ? 2 : 1 }
            }
        }
        append(lower, offset)
        ranges = parts
        heights = HeightIndex(Array(repeating: body.lineHeight, count: parts.count))
    }

    func page(containing index: Int) -> Int {
        var low = 0
        var high = ranges.count
        while low + 1 < high {
            let mid = (low + high) / 2
            if ranges[mid].location <= index { low = mid } else { high = mid }
        }
        return low
    }
}
