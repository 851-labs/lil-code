import Foundation

/// Presentation state is local to a window. The same thread can be read at
/// different depths without changing the conversation or rerunning any tool.
package struct TranscriptChoices {
    package typealias ID = TranscriptNode.ID
    private(set) var open: [ID: Bool] = [:]
    private(set) var wrapped = Set<ID>()
    private(set) var offsets: [ID: CGFloat] = [:]

    package init() {}

    package enum Action {
        case expand(ID, Bool)
        case wrap(ID)
        case scroll(ID, CGFloat)
    }

    package mutating func reduce(_ action: Action) {
        switch action {
        case .expand(let id, let value): open[id] = value
        case .wrap(let id):
            if !wrapped.insert(id).inserted { wrapped.remove(id) }
        case .scroll(let id, let offset): offsets[id] = offset
        }
    }
}

package struct TranscriptNode: Identifiable {
    package struct ID: Hashable {
        package enum Part: Hashable {
            case content, work, group, call, detail, images, actions
            case fence(Int)
        }
        let turn: UUID
        package let entry: UUID
        package let part: Part

        func fence(_ offset: Int) -> Self { Self(turn: turn, entry: entry, part: .fence(offset)) }
    }

    struct Line: Equatable {
        let title: String
        var symbol: String?
        var child = false
        var file: String?
    }

    enum Body {
        case message(Block)
        case line(Line)
        case detail(String, child: Bool)
        case images([ViewedImage])
        case actions(String)
    }

    package let id: ID
    var body: Body
    package internal(set) var children: [Self] = []
    package internal(set) var initiallyOpen = false

    package struct Row {
        var node: TranscriptNode
        package let parent: ID?
        let expanded: Bool?
        package var id: ID { node.id }
    }

    func appendRows(to rows: inout [Row], parent: ID?, choices: TranscriptChoices) {
        let open: Bool? = children.isEmpty ? nil : choices.open[id] ?? initiallyOpen
        rows.append(Row(node: self, parent: parent, expanded: open))
        if open == true {
            for child in children { child.appendRows(to: &rows, parent: id, choices: choices) }
        }
    }
}

/// Group structured events, never words from the transcript. The fallback for
/// unlabeled history is an ordered sequence of ordinary, independently sized rows.
package struct TranscriptPlan {
    package typealias Node = TranscriptNode
    package private(set) var nodes = [Node]()
    private(set) var codex = false
    private(set) var stoppedTurns = Set<UUID>()

    init(_ conversation: Conversation? = nil) {
        guard let conversation else { return }
        codex = conversation.draft.identity.provider == "Codex"
        let entries = conversation.entries
        var start: Int?
        nodes.reserveCapacity(entries.count)
        for i in entries.indices {
            let entry = entries[i]
            if codex && entry.startsTurn {
                if let start { appendTurn(entries[start..<i], phase: .idle) }
                start = i
            }
            if start == nil {
                nodes.append(
                    Node(id: .init(turn: entry.id, entry: entry.id, part: .content), body: .message(entry.block)))
            }
        }
        if let start { appendTurn(entries[start...], phase: conversation.phase) }
    }

    /// Appending a word to a live reply leaves every previous node unchanged.
    mutating func updateTail(_ entry: Entry) -> Node? {
        guard case .reply = entry.block, let last = nodes.last, last.id.entry == entry.id,
            case .message(.reply) = last.body
        else { return nil }
        nodes[nodes.count - 1].body = .message(entry.block)
        return nodes.last
    }

    func rows(_ choices: TranscriptChoices = TranscriptChoices()) -> [Node.Row] {
        var result: [Node.Row] = []
        result.reserveCapacity(nodes.count)
        for node in nodes { node.appendRows(to: &result, parent: nil, choices: choices) }
        return result
    }

    private mutating func appendTurn(_ entries: ArraySlice<Entry>, phase: Phase) {
        guard let start = entries.first else { return }
        func id(_ source: UUID, _ part: Node.ID.Part = .content) -> Node.ID {
            .init(turn: start.id, entry: source, part: part)
        }
        nodes.append(Node(id: id(start.id), body: .message(start.block)))
        let fallback: TurnRecord.Outcome = phase == .idle ? .completed : .running
        let outcome = start.turn?.outcome ?? fallback
        let duration = start.turn?.elapsed.map(TurnRecord.duration)
        var items = entries.dropFirst()
        let stopped: Bool
        if case .stopped(let notice) = outcome {
            stopped = true
            stoppedTurns.insert(start.id)
            if items.last?.id == notice { items = items.dropLast() }
            let label = duration.map { "You stopped after " + $0 } ?? "You stopped"
            nodes.append(Node(id: id(notice), body: .line(.init(title: label))))
        } else {
            stopped = false
        }

        // Final text and fenced attachments must stay siblings of work.
        let answer = items.firstIndex { $0.isAnswer } ?? items.endIndex
        let work = Self.workNodes(items[..<answer], turn: start.id)
        if outcome == .completed, !work.isEmpty, answer != items.endIndex {
            let title = duration.map { "Worked for " + $0 } ?? "Work details"
            nodes.append(Node(id: id(start.id, .work), body: .line(.init(title: title)), children: work))
        } else {
            nodes.append(contentsOf: work)
        }
        nodes.append(contentsOf: Self.workNodes(items[answer...], turn: start.id))
        if outcome == .failed, phase == .idle {
            nodes.append(
                Node(
                    id: id(start.id, .work),
                    body: .line(.init(title: "Turn failed", symbol: "exclamationmark.triangle"))))
        }
        if outcome == .completed || stopped {
            let parts = items[answer...].compactMap(\.answerText)
            let content =
                parts.isEmpty && stopped
                ? items.last(where: { $0.progress != nil })?.progress
                : parts.joined(separator: "\n\n")
            if let content, !content.isEmpty {
                nodes.append(Node(id: id(start.id, .actions), body: .actions(content)))
            }
        }
    }

    private static func workNodes(_ entries: ArraySlice<Entry>, turn: UUID) -> [Node] {
        var nodes = [Node]()
        var group = ToolGroup()
        func flush() {
            guard let first = group.members.first else { return }
            let groupID = Node.ID(turn: turn, entry: first.id, part: .group)
            if let images = group.images, !images.isEmpty {
                let strip = Node(id: .init(turn: turn, entry: first.id, part: .images), body: .images(images))
                let kind = ToolCall.Kind.images(images)
                nodes.append(
                    Node(
                        id: groupID, body: .line(.init(title: kind.label, symbol: kind.symbol)),
                        children: [strip], initiallyOpen: true))
            } else {
                let multiple = group.members.count > 1
                let calls = group.members.map { key, call in
                    var line = Node.Line(title: call.label, symbol: call.kind.symbol, child: multiple)
                    if case .read(let path) = call.kind { line.file = path }
                    var node = Node(id: .init(turn: turn, entry: key, part: .call), body: .line(line))
                    if let detail = call.detail, !detail.isEmpty {
                        node.children = [
                            Node(
                                id: .init(turn: turn, entry: key, part: .detail),
                                body: .detail(detail, child: multiple))
                        ]
                    }
                    return node
                }
                if multiple {
                    let summary = group.summary
                    let line = Node.Line(title: summary.title, symbol: summary.symbol)
                    nodes.append(Node(id: groupID, body: .line(line), children: calls))
                } else {
                    nodes.append(contentsOf: calls)
                }
            }
            group = ToolGroup()
        }
        for entry in entries {
            if case .work(.call(let call)) = entry.block {
                if !group.accepts(call) { flush() }
                group.members.append((entry.id, call))
                continue
            }
            flush()
            let id = Node.ID(turn: turn, entry: entry.id, part: .content)
            switch entry.block {
            case .work(.compaction(let phase)):
                if let title = phase.label {
                    nodes.append(Node(id: id, body: .line(.init(title: title, symbol: "doc.text"))))
                }
            case .work(.progress(let text)):
                nodes.append(Node(id: id, body: .message(.reply(text))))
            case .activity(let label, let detail):
                var node = Node(id: id, body: .line(.init(title: label, symbol: "wrench")))
                if !detail.isEmpty {
                    node.children.append(
                        Node(
                            id: .init(turn: turn, entry: entry.id, part: .detail),
                            body: .detail(detail, child: false)))
                }
                nodes.append(node)
            default:
                nodes.append(Node(id: id, body: .message(entry.block)))
            }
        }
        flush()
        return nodes
    }
}

extension Entry {
    var startsTurn: Bool {
        if case .prompt = block { return true }
        return turn != nil
    }

    fileprivate var progress: String? {
        if case .work(.progress(let text)) = block { return text }
        return nil
    }

    fileprivate var isAnswer: Bool {
        switch block {
        case .reply(let text): !text.isEmpty
        case .code: true
        default: false
        }
    }

    fileprivate var answerText: String? {
        switch block {
        case .reply(let text): text
        case .code(let file, let code): "```\(file)\n\(code)\n```"
        default: nil
        }
    }
}
