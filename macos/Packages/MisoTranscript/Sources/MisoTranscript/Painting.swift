import CoreGraphics
import Foundation

struct Painting {
    let context: CGContext
    let strip: CGRect
    let theme: TranscriptTheme
    let selection: (TranscriptLayout.Entry, Int, TranscriptLayout.Entry, Int)?
    var lines = [LineHit]()
    var blocks = [BlockHit]()
    var liveInk: CGRect?

    mutating func draw(
        _ entry: TranscriptLayout.Entry, mount: TranscriptRenderer.Mount, expanded: Bool,
        image: CGImage?, renderers: [String: any AttachmentRenderer]
    ) {
        let row = mount.row
        let block = row.node
        let rect = CGRect(x: row.inset, y: entry.y, width: row.availableWidth(strip.width), height: row.height)
        let kind: BlockHit.Kind
        var title = ""
        var expandable = false
        context.saveGState()
        defer { context.restoreGState() }
        context.clip(to: rect)
        if let body = row.text, let fragments = row.fragments {
            kind = body.code == nil ? .markdown : .code
            drawText(entry, body: body, fragments: fragments, rect: rect, pages: mount.pages)
        } else {
            switch block.body {
            case .tool(let name):
                kind = .tool
                title = name
                expandable = !block.children.isEmpty
                if expandable {
                    theme.drawLabel(
                        expanded ? "⌄" : "›", in: context, rect: rect.insetBy(dx: 3, dy: 0),
                        color: theme.secondary, bold: true)
                }
                theme.drawLabel(
                    name, in: context,
                    rect: CGRect(x: rect.minX + 19, y: rect.minY, width: rect.width - 19, height: rect.height),
                    color: theme.secondary, bold: true)
            case .image(let name):
                kind = .image
                title = name
                let imageWidth = min(rect.width * 0.55, max(40, rect.height - 12))
                let target = CGRect(x: rect.minX, y: rect.minY + 6, width: imageWidth, height: rect.height - 12)
                if let image {
                    let ratio = min(target.width / CGFloat(image.width), target.height / CGFloat(image.height))
                    let size = CGSize(width: CGFloat(image.width) * ratio, height: CGFloat(image.height) * ratio)
                    context.saveGState()
                    context.translateBy(x: target.minX, y: target.midY + size.height / 2)
                    context.scaleBy(x: 1, y: -1)
                    context.draw(image, in: CGRect(origin: .zero, size: size))
                    context.restoreGState()
                } else {
                    context.panel(target, color: theme.panel)
                }
                let label = CGRect(
                    x: target.maxX + 12, y: target.minY, width: max(0, rect.width - imageWidth - 12),
                    height: target.height)
                theme.drawLabel(
                    image == nil ? "Loading image…" : name, in: context, rect: label, color: theme.secondary)
            case .custom(let item):
                kind = .custom
                title = item.fallback
                renderers[item.kind]?.draw(item, in: context, rect: rect, theme: theme)
            case .text: return
            }
        }
        blocks.append(
            BlockHit(
                id: block.id, rect: rect, kind: kind, title: title, expandable: expandable, expanded: expanded))
    }

    private mutating func drawText(
        _ entry: TranscriptLayout.Entry, body: TextBody, fragments: FragmentIndex, rect: CGRect, pages: [Int: Page]
    ) {
        if body.kind == .rule {
            context.setFillColor(theme.separator)
            context.fill(CGRect(x: rect.minX, y: rect.midY, width: rect.width, height: 1))
            return
        }
        if body.code != nil { context.panel(rect.insetBy(dx: 0, dy: 3), color: theme.panel) }
        if body.quoteDepth > 0 {
            context.setFillColor(theme.separator)
            context.fill(CGRect(x: rect.minX, y: rect.minY + 3, width: 2, height: max(0, rect.height - 6)))
        }
        if let marker = body.marker {
            let x = rect.minX + body.leading - (body.code == nil ? 0 : 12) - 17
            theme.drawLabel(
                marker, in: context,
                rect: CGRect(x: x, y: rect.minY + body.top, width: 17, height: body.lineHeight),
                color: theme.secondary)
        }
        for pageIndex in pages.keys.sorted() {
            guard let page = pages[pageIndex] else { continue }
            var y = rect.minY + body.top + fragments.heights.offset(pageIndex)
            for line in page.lines {
                let frame = CGRect(x: rect.minX + body.leading, y: y, width: line.width, height: body.lineHeight)
                y += body.lineHeight
                guard frame.maxY > strip.minY, frame.minY < strip.maxY else { continue }
                if let (first, lower, last, upper) = selection, first.ordinal <= entry.ordinal,
                    last.ordinal >= entry.ordinal
                {
                    let from =
                        entry.ordinal == first.ordinal ? max(line.range.location, lower) : line.range.location
                    let to =
                        entry.ordinal == last.ordinal ? min(NSMaxRange(line.range), upper) : NSMaxRange(line.range)
                    if from < to {
                        let a = line.stops.first { $0.offset >= from }?.x ?? 0
                        let b = line.stops.first { $0.offset >= to }?.x ?? line.width
                        context.setFillColor(theme.selection)
                        context.fill(
                            CGRect(
                                x: frame.minX + min(a, b), y: frame.minY, width: abs(b - a), height: frame.height))
                    }
                }
                context.paint(line.line, rect: frame)
                lines.append(
                    LineHit(
                        id: entry.row.node.id, rect: frame, range: line.range, text: line.text, stops: line.stops))
            }
        }
    }
}
