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

    let document: MarkdownDocument
    let assets: TranscriptAssets

    /// A code panel ends the preceding selectable prose. At this point
    /// the next paragraph no longer depends on the previous one.
    struct Boundary {
        let block: Int
        let inline: Int
        let piece: Int
    }

    func parts(after start: Boundary?) -> (parts: [Part], boundary: Boundary?) {
        let text = document.text as NSString
        var result = [Part]()
        var prose = NSMutableAttributedString()
        var boundary = start
        var inline = start?.inline ?? 0
        var previous: MarkdownBlock?
        func flush() {
            guard prose.length > 0 else { return }
            result.append(.prose(prose))
            prose = NSMutableAttributedString()
            previous = nil
        }
        for index in document.blocks.indices.dropFirst(start?.block ?? 0) {
            let block = document.blocks[index]
            if case .code(let tag, _) = block.kind {
                if prose.length > 0 {
                    flush()
                    boundary = Boundary(block: index, inline: inline, piece: (start?.piece ?? 0) + result.count)
                }
                result.append(.fence(tag: tag, source: text.substring(with: block.range)))
                continue
            }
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
        flush()
        return (result, boundary)
    }

    private func paragraph(
        _ block: MarkdownBlock, previous: MarkdownBlock?, text: NSString,
        spans: ArraySlice<MarkdownInline>
    ) -> NSAttributedString {
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = 23
        style.maximumLineHeight = 23
        style.paragraphSpacingBefore = previous == nil ? 0 : 14
        let quote = CGFloat(min(4, block.quoteDepth)) * 14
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
            style.paragraphSpacingBefore = previous == nil || (previous?.listDepth ?? 0) > 0 ? 0 : 5
        } else if (previous?.listDepth ?? 0) > 0 {
            style.paragraphSpacingBefore = 9
        }
        var font = NSFont.systemFont(ofSize: 14)
        var color = block.quoteDepth > 0 ? NSColor.secondaryLabelColor : .textColor
        var value = text.substring(with: block.range)
        switch block.kind {
        case .heading(let level):
            font = .systemFont(ofSize: level == 1 ? 18 : 16, weight: .semibold)
            if previous != nil { style.paragraphSpacingBefore = 16 }
        case .tableRow(let header, _):
            if header { font = .systemFont(ofSize: 14, weight: .semibold) }
            style.tabStops = []
            style.defaultTabInterval = 100
            if let previous, case .tableRow = previous.kind { style.paragraphSpacingBefore = 0 }
        case .thematicBreak:
            value = "────────────────"
            color = .separatorColor
        default: break
        }
        let attributes: [NSAttributedString.Key: Any] = [
            .font: font, .foregroundColor: color, .paragraphStyle: style,
        ]
        let line = NSMutableAttributedString(string: value, attributes: attributes)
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
                    [.font: NSFont.monospacedSystemFont(ofSize: 13, weight: .regular), Reading.chip: true],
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
