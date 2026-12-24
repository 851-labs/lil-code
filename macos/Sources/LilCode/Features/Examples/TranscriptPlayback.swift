import AppKit

/// A local source feeding the same event reducer and 16 ms refresh used by the client.
/// Only the example owns the continuation. A preview can never submit a real turn.
@MainActor private final class PlaybackSource: ConversationSamples {
    let sample = MockClient()
    var projects: [String] { sample.projects }
    func branches(in project: String) -> [String] { sample.branches(in: project) }
    var accounts: [Account] { sample.accounts }
    let history: [Conversation] = []
    var output: AsyncStream<Event>.Continuation?

    func run(_ turn: Turn) -> AsyncStream<Event> {
        let (stream, sender) = AsyncStream<Event>.makeStream()
        output = sender
        return stream
    }
}

package struct PlaybackTurn: Codable, Sendable {
    package let prompt: String
    package let reply: String

    package init(_ prompt: String, _ reply: String) {
        self.prompt = prompt
        self.reply = reply
    }
}

/// The Pixelbook driver owns the clock. Keep knowledge of internal client types here,
/// beside the other examples, without adding observers to the shipped renderer.
@MainActor package final class TranscriptPlayback {
    private let source = PlaybackSource()
    private let content: Content
    private let thread: UUID
    private let other: UUID
    private let middle: UUID?
    private let indices: [UUID: Int]
    var model: ConversationModel { content.model }
    var transcript: Transcript { content.transcript }
    package let window: NSWindow
    package var editor: NSTextView { content.composer.editor }
    package var viewport: NSView { transcript }
    // AppKit includes the rows behind the transparent title bar in visibleRect.
    // Keep benchmark checks and captures in the same area a reader can use.
    package var readingBounds: CGRect {
        viewport.bounds.divided(atDistance: transcript.toolbarHeight, from: .minYEdge).remainder
    }
    package func visibleRect(of view: NSView) -> CGRect {
        view.visibleRect.intersection(view.convert(readingBounds, from: viewport))
    }
    package var scroll: NSScrollView { transcript.scroll }
    package var following: Bool { transcript.follow }
    package var mounted: Int { transcript.mountedCount }
    package var offset: CGFloat { scroll.documentVisibleRect.minY }
    package var range: CGFloat { max(0, transcript.canvas.frame.height - scroll.documentVisibleRect.height) }
    package var column: CGFloat { min(Transcript.columnWidth, scroll.contentSize.width - 68) }
    package var settled: Bool { model.current?.phase == .idle }

    package init(_ turns: [PlaybackTurn], selected: Bool = true, tools: Bool = false) {
        var entries: [Entry] = []
        entries.reserveCapacity(turns.count * 2)
        for (i, turn) in turns.enumerated() {
            entries.append(
                Entry(.prompt(turn.prompt), id: Self.id(i * 2), turn: .init(outcome: .completed, elapsed: 4)))
            entries.append(Entry(.reply(turn.reply), id: Self.id(i * 2 + 1)))
        }
        let conversation =
            tools
            ? CodexExample.walk
            : Conversation(
                id: Self.id(entries.count), project: "lil-code", title: "Review the examples", entries: entries)
        let spare = Conversation(
            project: "lil-code", title: "Release notes",
            entries: [
                Entry(.prompt("Ready?")), Entry(.reply("All checks passed.")),
            ])
        thread = conversation.id
        other = spare.id
        middle = entries.isEmpty ? nil : entries[(turns.count / 2) * 2].id
        indices = Dictionary(uniqueKeysWithValues: conversation.entries.enumerated().map { ($1.id, $0) })
        var history = [conversation, spare]
        if tools { history += Self.toolExamples }
        let model = ConversationModel(client: source, history: history)
        if selected { model.perform(.select(thread)) }
        content = Content(model: model)
        window = makeWindow(content: content, size: CGSize(width: 1180, height: 800))
        window.title = "Pixelbook · Transcript measurement"
        transcript.assets.openWeb = { _ in }
    }

    private static func id(_ index: Int) -> UUID {
        UUID(
            uuid: (
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, UInt8(truncatingIfNeeded: index >> 24),
                UInt8(truncatingIfNeeded: index >> 16), UInt8(truncatingIfNeeded: index >> 8),
                UInt8(truncatingIfNeeded: index)
            ))
    }

    package func select(_ primary: Bool) { model.perform(.select(primary ? thread : other)) }
    package func closeThread() { model.perform(.new(model.project)) }
    package func latest() { transcript.latest.invoke() }

    package func move(to y: CGFloat) {
        scroll.contentView.scroll(to: CGPoint(x: 0, y: min(range, max(0, y))))
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    package func jumpToMiddle() {
        if indices.count > 2, let middle, let row = transcript.rows.first(where: { $0.id.entry == middle }) {
            transcript.start(transcript.choices, at: row.id)
        } else if let reply = replies.first, reply.pieceCount > 1 {
            move(to: reply.frame.minY + reply.origin(of: reply.pieceCount / 2) - transcript.toolbarHeight)
        } else {
            move(to: range / 2)
        }
    }

    package func beginReply() {
        model.draft.text = "Check the next revision."
        model.perform(.send)
        window.makeFirstResponder(editor)
    }

    package func append(_ text: String) { source.output?.yield(.delta(text)) }
    package func finish(cancel: Bool) {
        if cancel { model.perform(.stop) }
        source.output?.finish()
        source.output = nil
    }

    package var answer: String? {
        guard let entries = model.current?.entries else { return nil }
        for entry in entries.reversed() {
            if case .reply(let text) = entry.block { return text }
        }
        return nil
    }

    var replies: [MarkdownReply] { transcript.views.values.compactMap { $0 as? MarkdownReply } }

    package var totalPieces: Int { replies.reduce(0) { $0 + $1.pieceCount } }
    package var mountedPieces: Int { replies.reduce(0) { $0 + $1.pieces.count } }

    /// Used only by the untimed replay to check that recycled views display the
    /// numbered answer belonging to the entry. Reading the full text can be costly.
    package var visibleReplyStarts: [Int: String] {
        var result = [Int: String]()
        for (id, view) in transcript.views {
            guard let index = indices[id.entry], let reply = view as? MarkdownReply,
                !visibleRect(of: reply).isEmpty, let text = reply.pieces.first as? NSTextView
            else { continue }
            result[index] = String(text.string.prefix(64))
        }
        return result
    }

    package func showsPiece(_ index: Int) -> Bool {
        guard let piece = replies.first?.piece(at: index) else { return false }
        return !visibleRect(of: piece).isEmpty
    }

    package var readingPoint: (index: Int, offset: Double)? {
        guard let anchor = transcript.anchor, let index = indices[anchor.id.entry] else { return nil }
        return (index, anchor.offset)
    }
    package var lastReplyReady: Bool {
        guard let last = model.current?.entries.last, case .reply = last.block else {
            return !transcript.views.isEmpty
        }
        return transcript.views.contains { key, view in
            key.entry == last.id && (view as? MarkdownReply)?.pieces.isEmpty == false
        }
    }

    /// Read the actual text storage after asynchronous Markdown updates. A revision in
    /// the conversation model alone says nothing about what has reached TextKit.
    package var visibleTail: String? {
        guard following, let reply = replies.max(by: { $0.frame.maxY < $1.frame.maxY }),
            let piece = reply.pieces.last, !visibleRect(of: piece).isEmpty,
            let text = (piece as? NSTextView) ?? (piece as? BlockRow)?.body,
            let storage = text.textStorage
        else { return nil }
        let range = NSRange(location: max(0, storage.length - 24), length: min(24, storage.length))
        return storage.mutableString.substring(with: range)
    }

    /// Avoid walking the 10,000-row plan or forcing offscreen glyph layout on each tick.
    package func inspect() -> (first: Int?, blank: Bool, wrong: Bool) {
        let rect = scroll.documentVisibleRect.divided(atDistance: transcript.toolbarHeight, from: .minYEdge)
            .remainder
        var first: Int?
        var content = false
        var wrong = false
        for (id, view) in transcript.views where view.frame.intersects(rect) && !view.isHidden {
            if id.part == .content, let index = indices[id.entry] { first = min(first ?? index, index) }
            if let reply = view as? MarkdownReply {
                if reply.pieces.isEmpty { continue }
                let y = rect.minY - reply.frame.minY
                var a = 0
                var b = reply.pieces.count
                while a < b {
                    let mid = (a + b) / 2
                    if reply.pieces[mid].frame.maxY < y { a = mid + 1 } else { b = mid }
                }
                if a < reply.pieces.count {
                    let piece = reply.pieces[a]
                    let text = (piece as? NSTextView) ?? (piece as? BlockRow)?.body
                    if piece.frame.minY < y + rect.height && !piece.isHidden {
                        content = true
                        if let length = text?.textStorage?.length, length == 0 && piece.frame.height > rect.height
                        {
                            wrong = true
                        }
                    }
                }
            } else if let row = view as? BlockRow {
                content = true
                if let i = indices[id.entry], let entries = model.current?.entries, entries.indices.contains(i),
                    case .prompt(let expected) = entries[i].block, row.body.string != expected
                {
                    wrong = true
                }
            } else if !(view is AnswerActions) {
                content = true
            }
        }
        return (first, !content, wrong)
    }
}
