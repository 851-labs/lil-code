import CoreGraphics
import Foundation
import MarkdownBlocks
import RuneHighlights

public enum RenderError: Error { case invalidViewport, bitmapUnavailable }

/// Dedicated storage for a single raster. The renderer writes into this
/// allocation until render returns. Recycle it only when its owner is released.
public protocol TranscriptBitmapStorage: AnyObject, Sendable {
    var pixels: UnsafeMutableRawBufferPointer { get }
}

/// Serial worker-owned state. A mounted row owns only its nearby shaped
/// fragments. Hidden children have neither metrics nor a mounted row.
public final class TranscriptRenderer {
    final class Mount {
        let row: Row
        var tokens = [RuneToken]()
        var pages = [Int: Page]()
        var raster: TextRaster?

        init(_ row: Row) { self.row = row }
    }

    let layout: TranscriptLayout
    private let syntax: RuneHighlighter?
    private var activeMarkdown: (namespace: String, document: MarkdownDocument)?
    private(set) var theme: TranscriptTheme
    let renderers: [String: any AttachmentRenderer]
    private(set) var images: [String: CGImage] = [:]
    private(set) var mounts: [String: Mount] = [:]
    public var selection: TranscriptSelection?
    public var cachesEnabled = true
    public var hasHighlighter: Bool { syntax != nil }
    public var following: Bool { layout.following }
    public var anchor: TextPosition? { layout.anchor()?.position }
    public var offset: CGFloat { layout.top }
    public var contentHeight: CGFloat { layout.height }

    public init(
        history: [TranscriptBlock], reply: [TranscriptBlock], continuation: [TranscriptBlock] = [],
        expanded: Set<String> = [], theme: TranscriptTheme,
        renderers: [String: any AttachmentRenderer] = [:], libraryURL: URL? = nil
    ) {
        if let libraryURL {
            syntax = try? RuneHighlighter(libraryURL: libraryURL)
        } else {
            syntax = try? RuneHighlighter()
        }
        self.theme = theme
        self.renderers = renderers
        layout = TranscriptLayout(expanded: expanded, customKinds: Set(renderers.keys))
        layout.replace(.history, with: history)
        layout.replace(.reply, with: reply)
        layout.replace(.continuation, with: continuation)
    }

    public func updateTheme(_ theme: TranscriptTheme) {
        self.theme = theme
        mounts.removeAll()
    }

    public func replyMatches(_ expected: [TranscriptBlock]) -> Bool { layout.replyMatches(expected) }
    public func replaceReply(_ blocks: [TranscriptBlock]) {
        activeMarkdown = nil
        layout.replace(.reply, with: blocks)
    }

    /// Reparse the complete reply. Later link definitions and closing markup
    /// can affect earlier rows. Only a proven unchanged prefix skips indexing.
    @discardableResult
    public func replaceMarkdownReply(_ namespace: String, source: String) -> Int {
        let document = MarkdownParser.parse(source)
        let prefix: (blocks: Int, spans: Int)
        if cachesEnabled, let activeMarkdown, activeMarkdown.namespace == namespace {
            prefix = document.sharedPrefix(with: activeMarkdown.document)
        } else {
            prefix = (0, 0)
        }
        let blocks = TranscriptBlock.markdown(
            namespace, document: document, firstBlock: prefix.blocks, firstSpan: prefix.spans)
        if prefix.blocks > 0 {
            layout.replaceMarkdownSuffix(keeping: prefix.blocks, with: blocks)
        } else {
            layout.replace(.reply, with: blocks)
        }
        activeMarkdown = cachesEnabled ? (namespace, document) : nil
        return blocks.count
    }
    public func replaceContinuation(_ blocks: [TranscriptBlock]) { layout.replace(.continuation, with: blocks) }
    public func toggle(_ id: String) { layout.toggle(id) }
    public func scroll(by delta: CGFloat) { layout.scroll(by: delta) }
    public func jump(_ position: TextPosition, offset: CGFloat = 0) { layout.jump(position, offset: offset) }
    public func follow() { layout.follow() }
    public func copy(_ selection: TranscriptSelection) -> String { layout.copy(selection) }

    public func setImage(_ image: CGImage?, for id: String) {
        images[id] = image
        guard let entry = layout.entry(id), case .image = entry.row.node.body else { return }
        layout.preservingAnchor { layout.didMeasure(entry.row, height: imageHeight(entry.row)) }
    }

    private func imageHeight(_ row: Row) -> CGFloat {
        guard let image = images[row.node.id] else { return 48 }
        let ratio = CGFloat(image.height) / CGFloat(image.width)
        return min(108, max(56, row.availableWidth(layout.width) * ratio)) + 12
    }

    private func mount(_ row: Row, stats: inout ViewportMetrics) -> Mount {
        if let prior = mounts[row.node.id], prior.row === row { return prior }
        let mounted = Mount(row)
        if let body = row.text, let language = body.code, !language.isEmpty, let syntax {
            do {
                stats.syntaxScans += 1
                mounted.tokens = try syntax.highlight(body.text, language: language)
            } catch {
                stats.syntaxFailures += 1
            }
        }
        mounts[row.node.id] = mounted
        return mounted
    }

    /// Measure a bounded interval, refining estimates as lines wrap. No line
    /// before the first visible page is shaped to find the start position.
    private func measure(_ mount: Mount, start: CGFloat, end: CGFloat, stats: inout ViewportMetrics) {
        let row = mount.row
        stats.measuredBlocks += 1
        let width = row.availableWidth(layout.width)
        if let body = row.text, let fragments = row.fragments {
            if body.kind == .rule { return }
            let shape = TextLayout(theme: theme)
            let maxWidth = width - body.leading - (body.code == nil ? 0 : 12)
            // When following, work back from the last fragment. Measuring
            // forward from an estimated height can leave the real last page
            // below the viewport after a single long paragraph wraps.
            let reverse = layout.following && end >= row.height
            let first = reverse ? fragments.ranges.count - 1 : fragments.heights.index(at: start - body.top)
            var remaining =
                reverse ? row.height - start - body.bottom : end - body.top - fragments.heights.offset(first)
            var next = [Int: Page]()
            var i = first
            while fragments.ranges.indices.contains(i), remaining > 0 {
                let page: Page
                if let cached = mount.pages[i] {
                    page = cached
                } else {
                    page = shape.prepare(body, range: fragments.ranges[i], width: maxWidth, tokens: mount.tokens)
                    stats.shapedLines += page.lines.count
                }
                next[i] = page
                let h = body.lineHeight * CGFloat(max(1, page.lines.count))
                if fragments.heights[i] != h { row.fragments?.heights[i] = h }
                remaining -= h
                i += reverse ? -1 : 1
            }
            mount.pages = next
            if let total = row.fragments?.heights.total {
                layout.didMeasure(row, height: body.top + total + body.bottom)
            }
        } else {
            switch row.node.body {
            case .image: layout.didMeasure(row, height: imageHeight(row))
            case .custom(let attachment):
                guard let renderer = renderers[attachment.kind] else { return }
                let measured = renderer.height(for: attachment, width: width)
                layout.didMeasure(row, height: measured.isFinite ? min(2048, max(24, ceil(measured))) : 44)
            default: break
            }
        }
    }

    private func prepare(overscan: CGFloat, stats: inout ViewportMetrics) -> [TranscriptLayout.Entry] {
        var entries = [TranscriptLayout.Entry]()
        // Measurements above the anchor change its absolute coordinate.
        // Converge without a full-document measurement or an unbounded loop.
        for _ in 0..<6 {
            entries.removeAll(keepingCapacity: true)
            let before = layout.top
            let lower = max(0, before - overscan)
            let upper = before + layout.viewport + overscan
            layout.preservingAnchor {
                var y = lower
                while y < upper, let entry = layout.entry(at: y) {
                    let mounted = mount(entry.row, stats: &stats)
                    measure(mounted, start: lower - entry.y, end: upper - entry.y, stats: &stats)
                    entries.append(entry)
                    guard entry.end > y else { break }
                    y = entry.end
                }
            }
            if before == layout.top { break }
        }
        var visible = [String: Mount]()
        for entry in entries {
            let id = entry.row.node.id
            if let mounted = mounts[id] {
                visible[id] = mounted
                stats.mountedPages += mounted.pages.count
                for page in mounted.pages.values {
                    stats.retainedLines += page.lines.count
                    stats.coloredSpans += page.coloredSpans
                }
            }
        }
        mounts = visible
        stats.mountedBlocks = visible.count
        stats.indexedBlocks = layout.count
        return entries
    }

    /// A presenter may supply shared memory for one BGRA8 strip. Leave the
    /// allocation untouched until the last reference to the image is released.
    public func render(
        size: CGSize, scale: CGFloat = 2, overscan: CGFloat = 72,
        storage: ((_ width: Int, _ height: Int, _ bytesPerRow: Int) -> (any TranscriptBitmapStorage)?)? = nil
    ) throws -> TranscriptFrame {
        guard size.width.isFinite, size.height.isFinite, scale.isFinite, overscan.isFinite,
            (120...4096).contains(size.width), (32...4096).contains(size.height),
            (1...3).contains(scale), (0...512).contains(overscan)
        else { throw RenderError.invalidViewport }
        if !cachesEnabled || layout.width != size.width { mounts.removeAll() }
        layout.setSize(size)
        var stats = ViewportMetrics()
        let entries = prepare(overscan: overscan, stats: &stats)
        let origin = floor(max(0, layout.top - overscan) * scale) / scale
        let bottom = max(layout.top + size.height, min(layout.height, layout.top + size.height + overscan))
        let width = Int(ceil(size.width * scale))
        let height = Int(ceil((bottom - origin) * scale))
        let info = CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
        guard width * height <= 16_777_216 else { throw RenderError.bitmapUnavailable }
        let stride = (width * 4 + 255) & ~255
        let backing = storage?(width, height, stride)
        let memory = backing?.pixels
        if let memory, memory.count < stride * height || memory.baseAddress == nil {
            throw RenderError.bitmapUnavailable
        }
        guard
            let space = CGColorSpace(name: CGColorSpace.sRGB),
            let context = CGContext(
                data: memory?.baseAddress, width: width, height: height, bitsPerComponent: 8,
                bytesPerRow: stride, space: space, bitmapInfo: info)
        else { throw RenderError.bitmapUnavailable }
        context.setFillColor(theme.background)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.translateBy(x: 0, y: CGFloat(height))
        context.scaleBy(x: scale, y: -scale)
        context.translateBy(x: 0, y: -origin)
        let strip = CGRect(x: 0, y: origin, width: size.width, height: bottom - origin)
        var paint = Painting(
            context: context, strip: strip, theme: theme, selection: selection.flatMap(layout.ordered))
        for entry in entries {
            guard let mount = mounts[entry.row.node.id] else { continue }
            let start = paint.lines.count
            let offset = TextRaster.offset(for: entry, strip: strip, scale: scale, stride: stride)
            if cachesEnabled, selection == nil, let backing, let offset,
                mount.row.text != nil, mount.row.fragments?.ranges.count == mount.pages.count
            {
                if mount.raster?.reuse(
                    at: entry, destination: backing, offset: offset, stride: stride, scale: scale, paint: &paint
                ) == true {
                    stats.reusedTextBlocks += 1
                } else {
                    paint.draw(entry, mount: mount, expanded: false, image: nil, renderers: renderers)
                }
                if let hit = paint.blocks.last {
                    mount.raster = TextRaster(
                        storage: backing, offset: offset, stride: stride,
                        scale: scale, hit: hit, lines: paint.lines[start...])
                }
            } else {
                mount.raster = nil
                paint.draw(
                    entry, mount: mount, expanded: layout.expanded.contains(entry.row.node.id),
                    image: images[entry.row.node.id], renderers: renderers)
            }
            if entry.y >= layout.replyStart, entry.y < layout.replyEnd, paint.lines.count > start,
                let last = paint.lines[start...].last(where: { $0.rect.width > 0 && $0.range.length > 0 })
            {
                paint.liveInk = last.rect
            }
        }
        // A detached reader can see an older part of the same reply. Do not
        // credit those lines as a presented revision of the live tail.
        if layout.replyEnd > bottom || layout.replyEnd <= origin { paint.liveInk = nil }
        stats.drawnLines = paint.lines.count
        let image: CGImage
        if let backing, let pointer = memory?.baseAddress {
            // A read-only wrapper lets the CGImage share the same allocation
            // without forcing a copy of the mutable context's backing store.
            let data = NSData(
                bytesNoCopy: pointer, length: stride * height,
                deallocator: { _, _ in
                    withExtendedLifetime(backing) {}
                })
            guard let provider = CGDataProvider(data: data),
                let snapshot = CGImage(
                    width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                    bytesPerRow: stride, space: space, bitmapInfo: CGBitmapInfo(rawValue: info),
                    provider: provider,
                    decode: nil, shouldInterpolate: true, intent: .defaultIntent)
            else { throw RenderError.bitmapUnavailable }
            image = snapshot
        } else {
            guard let snapshot = context.makeImage() else { throw RenderError.bitmapUnavailable }
            image = snapshot
        }
        return TranscriptFrame(
            image: image, scale: scale, origin: origin, top: layout.top, viewport: size,
            documentHeight: layout.height, following: layout.following, liveInk: paint.liveInk,
            blocks: paint.blocks,
            lines: paint.lines, metrics: stats)
    }
}
