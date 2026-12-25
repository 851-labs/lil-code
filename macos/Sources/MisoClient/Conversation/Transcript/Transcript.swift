import AppKit
import MisoMacUI

package final class Transcript: Surface {
    package typealias ID = TranscriptNode.ID
    package typealias Row = TranscriptNode.Row
    package static let columnWidth: CGFloat = 736
    let canvas = Surface()
    package let footer = TurnFooter()
    package internal(set) lazy var scroll = scrollView(canvas, forwardsAtEdges: true)
    package let latest = TranscriptButton("arrow.down", "Jump to latest", circular: true)
    private var thread: UUID?
    package private(set) var plan = TranscriptPlan()
    private var sourceCount = 0
    private var revision: UInt64 = 0
    private(set) var streaming = false
    private var heights = RowHeights()
    private var measured: [ID: CGFloat] = [:]
    private var lastSize: CGSize = .zero
    package internal(set) var toolbarHeight: CGFloat = 0 {
        didSet {
            guard toolbarHeight != oldValue else { return }
            scroll.scrollerInsets.top = toolbarHeight
            lastSize = .zero
            needsLayout = true
        }
    }
    private var positioning = false
    private var anchors: [UUID: Anchor] = [:]
    private var preferences: [UUID: TranscriptChoices] = [:]
    private var pendingAnchor: Anchor?
    private let top: CGFloat = 23
    package private(set) var choices = TranscriptChoices()
    package private(set) var follow = true
    package private(set) var rows = [Row]()
    package private(set) var views: [ID: NSView] = [:]
    // Rebind visible rows in place. Keep at most one small viewport of
    // empty detached controls across New Thread or a short conversation.
    private var prompts = [BlockRow]()
    private var replies = [MarkdownReply]()
    private var answers = [AnswerActions]()
    package var assets = TranscriptAssets() {
        didSet { if assets.revision != oldValue.revision { position() } }
    }
    package var mountedCount: Int { views.count }

    /// Keep a visible item stationary when earlier rows change height.
    package struct Anchor {
        package let id: ID
        package let offset: CGFloat
        var piece: MarkdownReply.Bookmark?
    }

    package var anchor: Anchor? {
        let offset = scroll.documentVisibleRect.minY - top
        let index = heights.index(at: offset)
        guard rows.indices.contains(index) else { return nil }
        let id = rows[index].id
        let y = offset - heights.top(of: index)
        return Anchor(id: id, offset: y, piece: (views[id] as? MarkdownReply)?.bookmark(at: y))
    }

    package init() {
        super.init()
        add(scroll, latest)
        canvas.addSubview(footer)
        latest.invoke = { [weak self] in self?.toLatest() }
        latest.isHidden = true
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

    package func show(_ item: Conversation?, agent: String = "Mock agent", available: Bool = true) {
        let switched = item?.id != thread
        if !switched, streaming, let item, item.phase == .streaming, item.entries.count == sourceCount,
            item.workRevision == revision, let tail = item.entries.last, let node = plan.updateTail(tail),
            rows.last?.id == node.id
        {
            rows[rows.count - 1].node = node
            position()
            return
        }
        var restore = follow ? nil : anchor
        if switched {
            if let thread {
                anchors[thread] = restore
                preferences[thread] = choices
            }
            thread = item?.id
            choices = thread.flatMap { preferences[$0] } ?? TranscriptChoices()
            restore = thread.flatMap { anchors[$0] }
            if case .waiting = item?.phase { restore = nil }
            measured.removeAll(keepingCapacity: true)
            // Follow mode mounts from the tail. Reuse rows in place when
            // both conversations have a similar mix of text and code.
            for row in views.values.sorted(by: { $0.frame.minY < $1.frame.minY }) {
                if let prompt = row as? BlockRow, prompt.preparePromptForReuse() {
                    prompts.append(prompt)
                } else if let reply = row as? MarkdownReply, reply.prepareForReuse() {
                    replies.append(reply)
                } else if let actions = row as? AnswerActions, actions.prepareForReuse() {
                    answers.append(actions)
                } else {
                    row.removeFromSuperview()
                }
            }
            views.removeAll(keepingCapacity: true)
            fadeIn()
        }
        sourceCount = item?.entries.count ?? 0
        revision = item?.workRevision ?? 0
        streaming = item?.phase == .streaming
        plan = TranscriptPlan(item)
        let live = streaming && plan.codex
        footer.show(live ? .idle : item?.phase ?? .idle, agent: agent, available: available)
        rebuild(restore: restore)
        if switched {
            Self.detach(&prompts) { $0.clearPrompt() }
            Self.detach(&replies) { $0.clearProse() }
            Self.detach(&answers) { _ in true }
        }
    }

    private static func detach<T: NSView>(_ pool: inout [T], clear: (T) -> Bool) {
        var room = 8
        pool.removeAll { view in
            let used = view.superview != nil
            if used { view.removeFromSuperview() }
            guard room > 0, !used || clear(view) else { return true }
            room -= 1
            return false
        }
    }

    func answerRow() -> AnswerActions { answers.popLast() ?? AnswerActions() }

    func promptRow(for block: Block) -> BlockRow {
        if case .prompt = block, let row = prompts.popLast() { return row }
        return BlockRow()
    }

    func replyRow(for text: String) -> MarkdownReply {
        if text.utf8.count <= MarkdownReply.synchronousLimit, let row = replies.popLast() { return row }
        return MarkdownReply()
    }

    /// Previews can start at any row with an explicit set of disclosure choices.
    /// They use exactly the same plan, measurements and controls as a chat window.
    package func start(_ state: TranscriptChoices, at id: ID? = nil) {
        choices = state
        rebuild(restore: id.map { Anchor(id: $0, offset: -top) })
    }

    private func rebuild(restore: Anchor?) {
        let previousFocus = window?.firstResponder as? NSView
        let focused = previousFocus.flatMap { focus in
            views.first { focus === $0.value || focus.isDescendant(of: $0.value) }?.key
        }
        rows = plan.rows(choices)
        heights = RowHeights()
        for (i, row) in rows.enumerated() {
            heights.append((measured[row.id] ?? row.estimatedHeight) + gap(at: i))
        }
        follow = restore == nil
        pendingAnchor = restore
        position()
        if let focused, views[focused] == nil {
            let work = ID(turn: focused.turn, entry: focused.turn, part: .work)
            if let header = disclosureButton(for: work) { window?.makeFirstResponder(header) }
        }
    }

    private func gap(at i: Int) -> CGFloat {
        let row = rows[i]
        let next = rows.indices.contains(i + 1) ? rows[i + 1] : nil
        if case .message(.prompt) = row.node.body { return 44 }
        if case .message(.prompt) = next?.node.body { return 31 }
        if row.expanded == true, next?.parent == row.id {
            if case .images = next?.node.body { return 11 }
            if case .line(let child) = next?.node.body, child.child { return 5 }
            if case .detail = next?.node.body { return 0 }
        }
        if row.indented {
            if next?.indented == true { return 0 }
            return 10
        }
        if case .actions = next?.node.body { return 7 }
        return 15
    }

    package func disclosureButton(for id: ID) -> ActionButton? {
        (views[id] as? ToolRow)?.header
    }

    func toggle(_ id: ID) {
        guard let index = rows.firstIndex(where: { $0.id == id }), let open = rows[index].expanded else { return }
        let pinned = Anchor(id: id, offset: scroll.documentVisibleRect.minY - top - heights.top(of: index))
        if open, let focus = window?.firstResponder as? NSView,
            let header = disclosureButton(for: id)
        {
            var hidden = Set([id])
            for row in rows[(index + 1)...] {
                guard let ancestor = row.parent, hidden.contains(ancestor) else { break }
                if let view = views[row.id], focus === view || focus.isDescendant(of: view) {
                    window?.makeFirstResponder(header)
                    break
                }
                hidden.insert(row.id)
            }
        }
        choices.reduce(.expand(id, !open))
        rebuild(restore: pinned)
    }

    func toggleLegacy(_ id: ID, open: Bool) {
        choices.reduce(.expand(id, open))
        follow = false
        position()
    }

    func toggleWrap(_ id: ID) {
        choices.reduce(.wrap(id))
        follow = false
        position()
    }

    func remember(_ id: ID, offset: CGFloat) { choices.reduce(.scroll(id, offset)) }

    @objc private func scrolled() {
        guard !positioning else { return }
        // A trackpad can move one point per tick. Snapping back inside a
        // multi-point threshold traps slow upward gestures at the bottom.
        follow = canvas.frame.height - scroll.documentVisibleRect.maxY < 0.5
        position()
    }

    func toLatest() {
        pendingAnchor = nil
        follow = true
        position()
    }

    private func origin(_ restore: Anchor) -> (index: Int, offset: CGFloat)? {
        if let index = rows.firstIndex(where: { $0.id == restore.id }) {
            return (index, restore.offset)
        }
        // Successful completion may have hidden the reader's current work item.
        if let index = rows.firstIndex(where: { $0.id.turn == restore.id.turn && $0.id.part == .work }) {
            return (index, 0)
        }
        return nil
    }

    private func measure(_ index: Int, width: CGFloat, viewport: MarkdownReply.Viewport) {
        let row = rows[index]
        let h = render(row, width: width, viewport: viewport)
        measured[row.id] = h
        heights.set(h + gap(at: index), at: index)
    }

    func mount<T: NSView>(_ id: ID, create: () -> T) -> T {
        if let row = views[id] as? T { return row }
        views[id]?.removeFromSuperview()
        let row = create()
        views[id] = row
        if row.superview !== canvas { canvas.addSubview(row) }
        return row
    }

    /// Measure outwards from the reading anchor. Correct estimates on demand
    /// without accumulating drift above it or mounting the entire history.
    func position(at offset: CGFloat? = nil) {
        // Keep anchors and follow distances in the unobscured viewport.
        // Only document placement includes the space behind the toolbar.
        var size = scroll.contentSize
        size.height -= toolbarHeight
        guard !positioning, size.width > 68, size.height > 1 else { return }
        positioning = true
        defer { positioning = false }
        let width = min(Self.columnWidth, size.width - 68)
        let left = (size.width - width) / 2
        let bookmark = pendingAnchor?.piece
        let restore = pendingAnchor.flatMap(origin)
        pendingAnchor = nil
        let start = offset ?? scroll.documentVisibleRect.minY
        let pivot = follow ? rows.count : restore?.index ?? heights.index(at: start - top)
        var within = follow ? 0 : restore?.offset ?? (start - top - heights.top(of: pivot))
        let buffer: CGFloat = 180
        var first = pivot
        var end = pivot
        var above: CGFloat = 0
        let wanted = follow ? size.height + buffer : buffer + max(0, -within)
        while first > 0 && above < wanted {
            first -= 1
            measure(first, width: width, viewport: .bottom(wanted - above))
            above += heights.top(of: first + 1) - heights.top(of: first)
        }
        var below: CGFloat = 0
        while end < rows.count && below < size.height + buffer + within {
            measure(
                end, width: width,
                viewport: .reading(
                    y: within - below, height: size.height + buffer, bookmark: end == pivot ? bookmark : nil))
            if end == pivot, let reply = views[rows[end].id] as? MarkdownReply {
                within += reply.adjustment
            }
            below += heights.top(of: end + 1) - heights.top(of: end)
            end += 1
        }
        let bottom = top + heights.total
        let footerHeight = footer.height(for: width)
        let height = max(size.height, bottom + (footer.isHidden ? 10 : footerHeight + 16))
        let y =
            follow
            ? height - size.height : min(height - size.height, max(0, top + heights.top(of: pivot) + within))
        var keep: Set<ID> = []
        for i in first..<end {
            let id = rows[i].id
            let rowTop = top + heights.top(of: i)
            let rowHeight = top + heights.top(of: i + 1) - rowTop - gap(at: i)
            views[id]?.place(left, toolbarHeight + rowTop, width, rowHeight)
            keep.insert(id)
        }
        for (id, row) in views where !keep.contains(id) {
            row.removeFromSuperview()
            views[id] = nil
        }
        footer.place(left, toolbarHeight + bottom, width, footerHeight)
        canvas.place(0, 0, size.width, toolbarHeight + height)
        if abs(scroll.documentVisibleRect.minY - y) >= 0.5 {
            scroll.contentView.scroll(to: CGPoint(x: 0, y: y))
            scroll.reflectScrolledClipView(scroll.contentView)
        }
        follow = height - y - size.height < 0.5
        latest.isHidden = follow
        latest.place(bounds.midX - 16, bounds.height - 44, 32, 32)
    }

    package override func layout() {
        super.layout()
        if lastSize != bounds.size {
            lastSize = bounds.size
            let start = scroll.documentVisibleRect.minY
            positioning = true
            scroll.frame = bounds
            positioning = false
            position(at: start)
        }
    }
}

extension TranscriptNode.Row {
    var indented: Bool {
        switch node.body {
        case .line(let line): line.child
        case .detail(_, let child): child
        default: false
        }
    }

    var estimatedHeight: CGFloat {
        switch node.body {
        case .message(.prompt): 46
        case .message(.reply): 70
        case .message(.code): 240
        case .images: 86
        case .actions: 26
        case .line(let line): line.child ? 33 : 23
        default: 23
        }
    }
}
