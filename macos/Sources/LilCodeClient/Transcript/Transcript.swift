import AppKit
import LilCodeUI

final class Transcript: Surface {
    let canvas = Surface()
    let footer = TurnFooter()
    lazy var scroll = scrollView(canvas)
    private let latest = GlassButton("arrow.down", "Jump to latest")
    private var rows: [UUID: BlockRow] = [:]
    private var expanded: Set<UUID> = []
    private var entries: [Entry] = []
    private var heights = RowHeights()
    private var thread: UUID?
    private var lastSize: CGSize = .zero
    private var positioning = false
    private var anchors: [UUID: Anchor] = [:]
    private let top: CGFloat = 23
    private let gap: CGFloat = 18
    private(set) var follow = true
    var mountedCount: Int { rows.count }

    /// The ID keeps the visible row stationary when preceding rows change height.
    struct Anchor {
        let id: UUID
        let offset: CGFloat
    }

    var anchor: Anchor? {
        let offset = scroll.documentVisibleRect.minY - top
        let index = heights.index(at: offset)
        guard entries.indices.contains(index) else { return nil }
        return Anchor(id: entries[index].id, offset: offset - heights.top(of: index))
    }

    init() {
        super.init()
        add(scroll, latest)
        canvas.addSubview(footer)
        latest.invoke = { [weak self] in self?.toLatest() }
        scroll.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(
            self, selector: #selector(scrolled),
            name: NSView.boundsDidChangeNotification, object: scroll.contentView)
    }
    required init?(coder: NSCoder) { nil }

    func focusReview() {
        guard !footer.isHidden else { return }
        toLatest()
        window?.makeFirstResponder(footer.secondary.isHidden ? footer.primary : footer.secondary)
    }

    func show(_ item: Conversation?, agent: String = "Mock agent", available: Bool = true) {
        let switched = item?.id != thread
        let oldHeight = footer.height
        let next = item?.entries ?? []
        let rebuilt = switched || entries.count > next.count || entries.first?.id != next.first?.id
        let previous = rebuilt && !follow ? anchor : nil
        if switched {
            if let thread { anchors[thread] = previous }
            thread = item?.id
            fadeIn()
        }
        footer.show(item?.phase ?? .idle, agent: agent, available: available)
        if rebuilt {
            heights = RowHeights()
            entries.removeAll(keepingCapacity: true)
            entries.reserveCapacity(next.count)
        }
        var dirty = rebuilt || oldHeight != footer.height
        // Keep our own index so the model can append output in place without
        // copying a shared history array for each streamed word.
        if let tail = entries.last, !tail.block.matchesForDisplay(next[entries.count - 1].block) {
            entries[entries.count - 1] = next[entries.count - 1]
            dirty = true
        }
        for entry in next.dropFirst(entries.count) {
            entries.append(entry)
            heights.append(estimatedHeight(entry.block) + gap)
            dirty = true
        }
        if rebuilt {
            var restore = switched ? thread.flatMap { anchors[$0] } : previous
            if switched, case .waiting = item?.phase { restore = nil }
            follow = restore == nil
            if let restore, let index = entries.firstIndex(where: { $0.id == restore.id }) {
                position(at: top + heights.top(of: index) + restore.offset)
                return
            }
        }
        if dirty { position() }
    }

    private func estimatedHeight(_ block: Block) -> CGFloat {
        switch block {
        case .prompt: 46
        case .reply: 70
        case .activity, .work: 26
        case .status: 22
        case .code: 240
        }
    }

    @objc private func scrolled() {
        guard !positioning else { return }
        follow = canvas.frame.height - scroll.documentVisibleRect.maxY < 10
        position()
    }

    func toLatest() {
        follow = true
        position()
    }

    private func row(at index: Int, width: CGFloat) -> BlockRow {
        let entry = entries[index]
        let id = entry.id
        let row = rows[id] ?? BlockRow()
        if rows[id] == nil {
            rows[id] = row
            canvas.addSubview(row)
            row.toggle = { [weak self] in
                guard let self else { return }
                if !expanded.insert(id).inserted { expanded.remove(id) }
                follow = false
                position()
            }
        }
        row.show(entry.block, expanded: expanded.contains(id))
        let measured = row.arrange(width: width)
        heights.set(measured + gap, at: index)
        return row
    }

    /// Start at the reading anchor and measure outwards. Offscreen estimates
    /// are corrected as rows appear, without accumulating drift above the anchor.
    private func position(at offset: CGFloat? = nil) {
        let size = scroll.contentSize
        guard !positioning, size.width > 68, size.height > 1 else { return }
        positioning = true
        defer { positioning = false }
        let width = min(760, size.width - 68)
        let left = (size.width - width) / 2
        let start = offset ?? scroll.documentVisibleRect.minY
        let pivot = follow ? entries.count : heights.index(at: start - top)
        let within = follow ? 0 : start - top - heights.top(of: pivot)
        let buffer: CGFloat = 180
        var first = pivot
        var end = pivot
        var above: CGFloat = 0
        let wanted = follow ? size.height + buffer : buffer
        while first > 0 && above < wanted {
            first -= 1
            _ = row(at: first, width: width)
            above += heights.top(of: first + 1) - heights.top(of: first)
        }
        var below: CGFloat = 0
        while end < entries.count && below < size.height + buffer + within {
            _ = row(at: end, width: width)
            below += heights.top(of: end + 1) - heights.top(of: end)
            end += 1
        }
        let bottom = top + heights.total
        let height = max(size.height, bottom + (footer.isHidden ? 10 : footer.height + 16))
        let y =
            follow
            ? height - size.height : min(height - size.height, max(0, top + heights.top(of: pivot) + within))
        var keep: Set<UUID> = []
        for i in first..<end {
            let id = entries[i].id
            let rowTop = top + heights.top(of: i)
            let rowHeight = top + heights.top(of: i + 1) - rowTop - gap
            rows[id]?.place(left, rowTop, width, rowHeight)
            keep.insert(id)
        }
        for (id, row) in rows where !keep.contains(id) {
            row.removeFromSuperview()
            rows[id] = nil
        }
        footer.place(left, bottom, width, footer.height)
        canvas.place(0, 0, size.width, height)
        if abs(scroll.documentVisibleRect.minY - y) >= 0.5 {
            scroll.contentView.scroll(to: CGPoint(x: 0, y: y))
            scroll.reflectScrolledClipView(scroll.contentView)
        }
        follow = height - y - size.height < 10
        latest.isHidden = follow
    }

    override func layout() {
        super.layout()
        if lastSize != bounds.size {
            lastSize = bounds.size
            let start = scroll.documentVisibleRect.minY
            positioning = true
            scroll.frame = bounds
            positioning = false
            position(at: start)
        }
        latest.place(bounds.midX - 18, bounds.height - 44, 36, 36)
    }
}
