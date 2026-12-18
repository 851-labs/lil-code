import AppKit
import CoreText
import Foundation
import MarkdownBlocks
import SourceHighlights

/// All Core Text layout objects stay on the renderer's serial worker.
struct ShapedLine {
    let line: CTLine
    let range: NSRange
    let text: String
    let width: CGFloat
    let stops: [Caret]

    init(_ line: CTLine, range: NSRange, page: String) {
        self.line = line
        let local = CTLineGetStringRange(line)
        self.range = NSRange(location: range.location + local.location, length: local.length)
        width = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
        var stops = [Caret]()
        var index = local.location
        let ns = page as NSString
        text = ns.substring(with: NSRange(location: local.location, length: local.length))
        while index <= local.location + local.length {
            let x = CTLineGetOffsetForStringIndex(line, index, nil)
            stops.append(Caret(x: x, offset: range.location + index))
            if index == local.location + local.length { break }
            index = NSMaxRange(ns.rangeOfComposedCharacterSequence(at: index))
        }
        self.stops = stops
    }
}

struct Page {
    let lines: [ShapedLine]
    let coloredSpans: Int
}

struct TextLayout {
    let theme: TranscriptTheme

    func prepare(_ body: TextBody, range: NSRange, width: CGFloat, tokens: [Highlight]) -> Page {
        let string = (body.text as NSString).substring(with: range)
        let font: CTFont
        switch body.kind {
        case .code: font = theme.mono
        case .heading(let level): font = level <= 2 ? theme.heading : theme.subhead
        case .table(let header): font = header ? theme.bold : theme.body
        default: font = theme.body
        }
        let color = body.quoteDepth > 0 ? theme.secondary : theme.label
        let value = NSMutableAttributedString(string: string, attributes: [.font: font, .coreTextColor: color])
        for run in body.styles {
            let clipped = NSIntersectionRange(range, run.range)
            guard clipped.length > 0 else { continue }
            let local = NSRange(location: clipped.location - range.location, length: clipped.length)
            switch run.kind {
            case .code: value.addAttribute(.font, value: theme.mono, range: local)
            case .link: value.addAttribute(.coreTextColor, value: theme.accent, range: local)
            case .strikethrough: value.addAttribute(.strikethroughStyle, value: 1, range: local)
            case .emphasis, .strong:
                let previous = value.attribute(.font, at: local.location, effectiveRange: nil)
                let traits = previous.map { CTFontGetSymbolicTraits($0 as! CTFont) } ?? []
                let bold =
                    run.kind == .strong || traits.contains(.traitBold)
                    || previous.map { CFEqual($0 as CFTypeRef, theme.bold) } == true
                let italic = run.kind == .emphasis || traits.contains(.traitItalic)
                value.addAttribute(
                    .font, value: italic ? (bold ? theme.boldItalic : theme.italic) : theme.bold, range: local)
            }
        }
        // Locate the first overlapping token without visiting all preceding lines.
        var lower = 0
        var upper = tokens.count
        while lower < upper {
            let mid = (lower + upper) / 2
            if NSMaxRange(tokens[mid].range) <= range.location { lower = mid + 1 } else { upper = mid }
        }
        var colored = 0
        for token in tokens[lower...] {
            guard token.range.location < NSMaxRange(range) else { break }
            let clipped = NSIntersectionRange(range, token.range)
            let local = NSRange(location: clipped.location - range.location, length: clipped.length)
            let tint = theme.color(for: token.role)
            if tint != theme.label { colored += 1 }
            value.addAttribute(.coreTextColor, value: tint, range: local)
        }
        if value.length == 0 {
            return Page(lines: [], coloredSpans: 0)
        }
        let setter = CTTypesetterCreateWithAttributedString(value)
        var start = 0
        var lines = [ShapedLine]()
        while start < value.length {
            var length = CTTypesetterSuggestLineBreak(setter, start, Double(max(1, width)))
            if length <= 0 {
                length = (string as NSString).rangeOfComposedCharacterSequence(at: start).length
            }
            let line = CTTypesetterCreateLine(setter, CFRange(location: start, length: length))
            lines.append(ShapedLine(line, range: range, page: string))
            start += length
        }
        return Page(lines: lines, coloredSpans: colored)
    }
}
