import AppKit
import MarkdownBlocks

/// Inline ranges are UTF-16 offsets in the parser's display text. Apply them
/// before inserting list markers or attachment glyphs, which shift those offsets.
@MainActor
struct MarkdownText {
    enum Part {
        case prose(NSAttributedString)
        case fence(tag: String?, source: String)
    }

    static let quoteIndent: CGFloat = 14
    let document: MarkdownDocument
    let assets: TranscriptAssets

    /// A selectable run of prose or a single fence. Index the whole reply, but
    /// allocate attributed strings, attachments and links only near the viewport.
    struct Piece {
        let blocks: Range<Int>
        let inline: Int
        let estimate: CGFloat
    }

    func index() -> [Piece] {
        var pieces: [Piece] = []
        var block = 0
        var inline = 0
        while block < document.blocks.count {
            let first = block
            let start = inline
            let estimate: CGFloat
            if case .code = document.blocks[first].kind {
                block += 1
                estimate = 102
            } else {
                while block < document.blocks.count {
                    if case .code = document.blocks[block].kind { break }
                    block += 1
                }
                estimate = CGFloat(block - first) * 31
            }
            let end = NSMaxRange(document.blocks[block - 1].range)
            while inline < document.inlines.count, document.inlines[inline].range.location < end {
                inline += 1
            }
            pieces.append(Piece(blocks: first..<block, inline: start, estimate: estimate))
        }
        return pieces
    }

    func part(_ piece: Piece) -> Part {
        let text = document.text as NSString
        let firstBlock = document.blocks[piece.blocks.lowerBound]
        if case .code(let tag, _) = firstBlock.kind {
            return .fence(tag: tag, source: text.substring(with: firstBlock.range))
        }
        let prose = NSMutableAttributedString()
        var inline = piece.inline
        var previous: MarkdownBlock?
        for block in document.blocks[piece.blocks] {
            let first = inline
            while inline < document.inlines.count,
                document.inlines[inline].range.location < NSMaxRange(block.range)
            { inline += 1 }
            let content = paragraph(
                block, previous: previous, text: text,
                spans: document.inlines[first..<inline])
            if prose.length > 0 {
                // A separator belongs to its preceding paragraph.
                prose.append(
                    NSAttributedString(
                        string: "\n",
                        attributes: prose.attributes(at: prose.length - 1, effectiveRange: nil)
                            .filter { [.font, .paragraphStyle].contains($0.key) }))
            }
            prose.append(content)
            previous = block
        }
        return .prose(prose)
    }

    private func paragraph(
        _ block: MarkdownBlock, previous: MarkdownBlock?, text: NSString,
        spans: ArraySlice<MarkdownInline>
    ) -> NSAttributedString {
        let style = NSMutableParagraphStyle()
        style.lineSpacing = ReplyFont.lineSpacing
        style.paragraphSpacingBefore = previous == nil ? 0 : 10
        if let previous, case .heading = previous.kind { style.paragraphSpacingBefore = 6 }
        let depth = min(4, block.quoteDepth)
        let quote = CGFloat(depth) * Self.quoteIndent
        var prefix = ""
        style.firstLineHeadIndent = quote
        style.headIndent = quote
        if block.listDepth > 0 {
            let offset = quote + CGFloat(min(5, block.listDepth) - 1) * 28
            style.headIndent = offset + 28
            style.firstLineHeadIndent = style.headIndent
            if let marker = block.listMarker {
                style.firstLineHeadIndent = offset + (marker == "•" ? 9 : 1)
                style.tabStops = [NSTextTab(textAlignment: .left, location: style.headIndent)]
                prefix = (block.taskChecked.map { $0 ? "☑" : "☐" } ?? marker) + "\t"
            }
            if let previous {
                style.paragraphSpacingBefore = previous.listDepth > 0 ? ReplyFont.lineSpacing : 6
            }
        } else if (previous?.listDepth ?? 0) > 0 {
            style.paragraphSpacingBefore = 9
        }
        var font = ReplyFont.body
        var color = block.quoteDepth > 0 ? NSColor.secondaryLabelColor : .textColor
        var value = text.substring(with: block.range)
        switch block.kind {
        case .heading(let level):
            font = ReplyFont.heading(level)
            style.headerLevel = level
            if previous != nil { style.paragraphSpacingBefore = 16 }
        case .tableRow(let header, _):
            if header { font = ReplyFont.tableHeading }
            style.tabStops = []
            style.defaultTabInterval = 100
            if let previous, case .tableRow = previous.kind { style.paragraphSpacingBefore = 4 }
        case .thematicBreak:
            // Copy a valid Markdown delimiter and draw one system separator
            // across the available width, even in a narrow split view.
            value = "---"
            color = .clear
        default: break
        }
        var attributes: [NSAttributedString.Key: Any] = [
            .font: font, .foregroundColor: color, .paragraphStyle: style,
        ]
        if depth > 0 { attributes[Reading.quoteDepth] = depth }
        if case .thematicBreak = block.kind { attributes[Reading.rule] = true }
        let line = NSMutableAttributedString(string: value, attributes: attributes)
        // A Markdown hard break stays within its block. An explicit newline
        // otherwise repeats TextKit's paragraph gap and list marker indent.
        let newline = (value as NSString).range(of: "\n")
        if newline.location != NSNotFound, let rest = style.mutableCopy() as? NSMutableParagraphStyle {
            rest.paragraphSpacingBefore = ReplyFont.lineSpacing
            rest.firstLineHeadIndent = rest.headIndent
            let start = NSMaxRange(newline)
            line.addAttribute(
                .paragraphStyle, value: rest, range: NSRange(location: start, length: line.length - start))
        }
        var icons = [(Int, String)]()
        for span in spans {
            let intersection = NSIntersectionRange(block.range, span.range)
            guard intersection.length > 0 else { continue }
            let range = NSRange(
                location: intersection.location - block.range.location, length: intersection.length)
            switch span.kind {
            case .emphasis, .strong:
                let trait: NSFontTraitMask = span.kind == .strong ? .boldFontMask : .italicFontMask
                line.applyFontTraits(trait, range: range)
            case .strikethrough:
                line.addAttribute(.strikethroughStyle, value: NSUnderlineStyle.single.rawValue, range: range)
            case .code:
                line.addAttributes(
                    [.font: ReplyFont.code, Reading.chip: true],
                    range: range)
            case .link(let destination):
                guard let target = assets.destination(destination) else { continue }
                line.addAttributes(
                    [.link: destination, .toolTip: destination, .foregroundColor: NSColor.linkColor], range: range)
                if case .image = target { icons.append((range.location, destination)) }
            }
        }
        for (location, destination) in icons.reversed() {
            let attachment = NSTextAttachment()
            attachment.image = NSImage(systemSymbolName: "photo", accessibilityDescription: "Image")?
                .withSymbolConfiguration(.init(paletteColors: [.linkColor]))
            attachment.bounds = NSRect(x: 0, y: -1, width: 12, height: 12)
            let icon = NSMutableAttributedString(attachment: attachment)
            icon.append(NSAttributedString(string: "\u{2009}", attributes: attributes))
            icon.addAttributes(
                [.link: destination, .paragraphStyle: style], range: NSRange(location: 0, length: icon.length))
            line.insert(icon, at: location)
        }
        if !prefix.isEmpty {
            line.insert(NSAttributedString(string: prefix, attributes: attributes), at: 0)
        }
        return line
    }
}
