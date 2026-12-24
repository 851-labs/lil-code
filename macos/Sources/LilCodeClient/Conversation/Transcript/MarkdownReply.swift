import AppKit
import LilCodeUI
import MarkdownBlocks

/// A reply can itself be much longer than the viewport. Keep contiguous prose
/// selectable, and mount only the prose runs and fences near the reader.
package final class MarkdownReply: Surface {
    struct Bookmark {
        let index: Int
        let offset: CGFloat
    }

    enum Viewport {
        case bottom(CGFloat)
        case reading(y: CGFloat, height: CGFloat, bookmark: Bookmark?)
    }

    private var original: String?
    private var assetRevision: UUID?
    private var pending: Task<Void, Never>?
    private var text: MarkdownText?
    private var index: [MarkdownText.Piece] = []
    private var heights = RowHeights()
    private var mounted: [Int: NSView] = [:]
    private var valid: Set<Int> = []
    private var measured: Set<Int> = []
    private var width: CGFloat?
    private var wrapped = Set<Int>()
    private var pendingBookmark: Bookmark?
    private var loading: NSTextField?
    private static let gap: CGFloat = 18

    static let synchronousLimit = 16_384

    // A new reply can have entirely different piece indices. Reuse visible
    // views by kind until the next synchronous arrange, never across an await.
    private var prose = [Reading]()
    private var fences = [BlockRow]()

    func prepareForReuse() -> Bool {
        guard pending == nil, !pieces.isEmpty else { return false }
        for view in pieces {
            if let reading = view as? Reading, reading.prepareForReuse() {
                prose.append(reading)
            } else if let panel = view as? BlockRow, panel.prepareFenceForReuse() {
                fences.append(panel)
            } else {
                view.removeFromSuperview()
            }
        }
        guard !prose.isEmpty || !fences.isEmpty else { return false }
        mounted.removeAll(keepingCapacity: true)
        pieces.removeAll(keepingCapacity: true)
        wrapped.removeAll(keepingCapacity: true)
        original = nil
        text = nil
        pendingBookmark = nil
        valid.removeAll(keepingCapacity: true)
        measured.removeAll(keepingCapacity: true)
        open = { _, _ in }
        wrap = { _ in }
        resized = {}
        return true
    }

    var viewport: Viewport?
    private(set) var adjustment: CGFloat = 0
    package private(set) var pieces = [NSView]()
    /// Only acknowledge bytes once parsing and the piece index have caught up.
    var renderedUTF8Count: Int? { pending == nil ? original?.utf8.count : nil }
    package var pieceCount: Int { index.count }
    package func piece(at i: Int) -> NSView? { mounted[i] }
    package func origin(of i: Int) -> CGFloat { heights.top(of: i) }

    /// Only small, plain text views can wait offscreen for a later reply.
    /// The parser output, links and prior layout must not travel with them.
    func clearProse() -> Bool {
        guard index.count == 1, fences.isEmpty, prose.count == 1, let body = prose.first,
            body.string.utf8.count <= 4096
        else { return false }
        index = []
        heights = RowHeights()
        body.display(NSAttributedString())
        return true
    }

    func bookmark(at y: CGFloat) -> Bookmark? {
        guard !index.isEmpty, y >= 0 else { return nil }
        let i = min(index.count - 1, heights.index(at: y))
        return Bookmark(index: i, offset: y - origin(of: i))
    }

    package var open: (String, Reading) -> Void = { _, _ in }
    package var wrap: (Int) -> Void = { _ in }
    package var resized: () -> Void = {}

    deinit { pending?.cancel() }

    package override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        measured.removeAll(keepingCapacity: true)
    }

    /// Scrolling revisits the same text every frame. Identical storage is
    /// sufficient, while independently supplied strings need exact UTF-8.
    private static func sameSource(_ left: String, _ right: String) -> Bool {
        guard left.utf8.count == right.utf8.count else { return false }
        var lhs = left
        var rhs = right
        return lhs.withUTF8 { a in
            rhs.withUTF8 { b in
                a.baseAddress == b.baseAddress || a.elementsEqual(b)
            }
        }
    }

    package func show(_ source: String, assets: TranscriptAssets, wraps: Set<Int>, streaming: Bool = false) {
        if wraps != wrapped {
            for i in wrapped.symmetricDifference(wraps) {
                (mounted[i] as? BlockRow)?.setWrapped(wraps.contains(i))
                measured.remove(i)
            }
            wrapped = wraps
        }
        if let original, assetRevision == assets.revision, Self.sameSource(source, original) { return }
        original = source
        assetRevision = assets.revision
        pending?.cancel()
        pending = nil
        if source.utf8.count <= Self.synchronousLimit {
            update(MarkdownParser.parse(source), assets: assets)
            return
        }
        // A late parse may not replace a newer delta or retain an unmounted row.
        pending = Task { [weak self] in
            guard !Task.isCancelled else { return }
            let document = await Task.detached(priority: .userInitiated) { MarkdownParser.parse(source) }.value
            guard let self, !Task.isCancelled else { return }
            pending = nil
            update(document, assets: assets)
            resized()
        }
    }

    private func update(_ document: MarkdownDocument, assets: TranscriptAssets) {
        // A late reference definition can restyle earlier prose. Reuse only
        // complete runs whose display bytes, styles and access are unchanged.
        let next = MarkdownText(document: document, assets: assets)
        let ranges = next.index()
        let prefix =
            text.flatMap { prior in
                prior.assets.revision == assets.revision ? document.sharedPrefix(with: prior.document).blocks : nil
            } ?? 0
        var updated = RowHeights()
        for (i, part) in ranges.enumerated() {
            if part.blocks.upperBound <= prefix, index.indices.contains(i), part.blocks == index[i].blocks {
                updated.append(heights.top(of: i + 1) - heights.top(of: i))
            } else {
                valid.remove(i)
                measured.remove(i)
                updated.append(part.estimate + Self.gap)
            }
        }
        text = next
        index = ranges
        heights = updated
        if viewport == nil {
            for i in index.indices { _ = mount(i) }
            retain(index.indices)
        }
    }

    private func mount(_ i: Int) -> NSView {
        let old = mounted[i]
        if valid.contains(i), let old { return old }
        guard let text else { preconditionFailure("Missing indexed Markdown") }
        let part = text.part(index[i])
        let view: NSView
        switch part {
        case .prose(let text, let tables):
            let reading = old as? Reading ?? prose.popLast() ?? Reading(markdown: true)
            // Attaching text at zero width makes TextKit lay out one glyph
            // per line before it learns the actual column width.
            if let width, reading.frame.width != width {
                reading.setFrameSize(NSSize(width: width, height: reading.frame.height))
            }
            reading.onLink = { [weak self, weak reading] value in
                guard let reading else { return }
                self?.open(value, reading)
            }
            reading.display(text, tables: tables)
            view = reading
        case .fence(let tag, let source):
            let panel = old as? BlockRow ?? fences.popLast() ?? BlockRow()
            // All panel controls fit inside its bounds. Let AppKit skip
            // redrawing offscreen buttons when the reply grows.
            if old !== panel { panel.clipsToBounds = true }
            panel.setWrapped(wrapped.contains(i))
            panel.toggleWrap = { [weak self] in self?.wrap(i) }
            let language = tag?.lowercased()
            let title: String
            switch language {
            case nil, "", "plain", "txt", "text", "plaintext": title = "Plain text"
            case "js", "javascript": title = "JavaScript"
            case "ts", "typescript": title = "TypeScript"
            case "json", "css", "html", "sql": title = language?.uppercased() ?? ""
            default: title = tag?.capitalized ?? "Plain text"
            }
            panel.show(.code(file: title, source: source), expanded: false, language: language)
            view = panel
        }
        if old !== view {
            old?.removeFromSuperview()
            mounted[i] = view
            if view.superview !== self { addSubview(view) }
        }
        valid.insert(i)
        return view
    }

    private func retain(_ visible: Range<Int>) {
        for row in prose { row.removeFromSuperview() }
        for row in fences { row.removeFromSuperview() }
        prose.removeAll(keepingCapacity: true)
        fences.removeAll(keepingCapacity: true)
        for (i, view) in mounted where !visible.contains(i) {
            view.removeFromSuperview()
            mounted[i] = nil
            valid.remove(i)
            measured.remove(i)
        }
        pieces = visible.compactMap { mounted[$0] }
    }

    package func arrange(width: CGFloat) -> CGFloat {
        adjustment = 0
        if width != self.width {
            self.width = width
            measured.removeAll(keepingCapacity: true)
        }
        guard !index.isEmpty else {
            retain(0..<0)
            return reservePendingReply()
        }

        loading?.removeFromSuperview()
        loading = nil
        let pivot: Int
        let above: CGFloat
        let below: CGFloat
        let offset: CGFloat
        switch viewport {
        case .bottom(let height):
            pivot = index.count
            above = height + Self.gap
            below = 0
            offset = 0
        case .reading(let y, let height, let saved):
            let point = saved ?? pendingBookmark ?? bookmark(at: y)
            pivot = min(point?.index ?? 0, index.count - 1)
            offset = point?.offset ?? y
            above = max(0, 120 - offset)
            below = max(0, height + offset)
        case nil:
            pivot = 0
            above = 0
            below = .greatestFiniteMagnitude
            offset = 0
        }
        pendingBookmark = nil
        var first = pivot
        var end = pivot
        var distance: CGFloat = 0
        while first > 0 && distance < above {
            first -= 1
            distance += measure(first, width: width)
        }
        distance = 0
        while end < index.count && distance < below {
            distance += measure(end, width: width)
            end += 1
        }
        if case .reading(let y, _, _) = viewport {
            adjustment = heights.top(of: pivot) + offset - y
        }
        retain(first..<end)
        for i in first..<end {
            let y = heights.top(of: i)
            mounted[i]?.place(0, y, width, heights.top(of: i + 1) - y - Self.gap)
        }
        return max(23, heights.total - Self.gap)
    }

    /// A large reply is parsed off the main actor. Reserve the viewport until
    /// it arrives so we don't build, then immediately discard, unrelated turns.
    private func reservePendingReply() -> CGFloat {
        guard pending != nil, let viewport else {
            loading?.removeFromSuperview()
            loading = nil
            pendingBookmark = nil
            return 23
        }
        let height: CGFloat
        switch viewport {
        case .bottom(let wanted):
            height = max(23, wanted)
        case .reading(let y, let visible, let saved):
            if let saved { pendingBookmark = saved }
            height = max(23, y + visible)
        }
        if loading == nil {
            let status = label("Loading reply…", 13, .secondaryLabelColor)
            addSubview(status)
            loading = status
        }
        loading?.place(0, max(0, height - 225), 180, 23)
        return height
    }

    private func measure(_ i: Int, width: CGFloat) -> CGFloat {
        let view = mount(i)
        if measured.insert(i).inserted {
            let h = (view as? BlockRow)?.arrange(width: width) ?? (view as? Reading)?.measure(width: width) ?? 0
            heights.set(h + Self.gap, at: i)
            return h + Self.gap
        }
        return heights.top(of: i + 1) - heights.top(of: i)
    }
}
