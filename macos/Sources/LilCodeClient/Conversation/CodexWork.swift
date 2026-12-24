import Foundation

/// Only public progress and display-safe operation metadata belong here.
/// The view has no access to the provider's event envelope or credentials.
package enum CodexWork: Equatable {
    case progress(String)
    case call(ToolCall)
    case compaction(Compaction)

    package enum Compaction {
        case running, completed, dismissed

        var label: String? {
            switch self {
            case .running: "Compacting context · This can take a few minutes"
            case .completed: "Context compacted"
            case .dismissed: nil
            }
        }
    }
}

/// Opaque references are resolved against the assets supplied with a conversation.
package struct ViewedImage: Equatable, Identifiable {
    package let id: String
    let name: String
    package let width: Int
    package let height: Int

    package init(id: String, name: String, width: Int, height: Int) {
        self.id = id
        self.name = name
        self.width = width
        self.height = height
    }
}

package struct ToolCall: Equatable {
    package enum Kind: Equatable {
        case searchWeb(String)
        case searchFiles(String)
        case read(String)
        case command(String)
        case images([ViewedImage])
        case edit(String)
        case computer(String)
        case integration(String)
        case other(String)

        var symbol: String {
            switch self {
            case .searchWeb, .searchFiles: "magnifyingglass"
            case .read: "book"
            case .command: "terminal"
            case .images: "photo.on.rectangle"
            case .edit: "pencil"
            case .computer: "display"
            case .integration: "puzzlepiece"
            case .other: "wrench"
            }
        }

        var label: String {
            switch self {
            case .searchWeb(let query): "Searched the web for \(query)"
            case .searchFiles(let query): query.isEmpty ? "Searched files" : "Searched files for \(query)"
            case .read(let path): "Read \((path as NSString).lastPathComponent)"
            case .command(let command): "Ran \(command)"
            case .images(let images): "Viewed \(images.count) \(images.count == 1 ? "image" : "images")"
            case .edit(let path): "Edited \((path as NSString).lastPathComponent)"
            case .computer(let name): name.isEmpty ? "Used computer" : "Used \(name)"
            case .integration(let name): name.isEmpty ? "Used integration" : "Used \(name) integration"
            case .other(let title): title.isEmpty ? "Used tool" : title
            }
        }

        var images: [ViewedImage]? {
            if case .images(let images) = self { return images }
            return nil
        }
    }

    let kind: Kind
    var title: String?
    var detail: String?
    var group: String?
    var groupTitle: String?

    package init(
        _ kind: Kind, title: String? = nil, detail: String? = nil, group: String? = nil,
        groupTitle: String? = nil
    ) {
        self.kind = kind
        self.title = title
        self.detail = detail
        self.group = group
        self.groupTitle = groupTitle
    }

    var label: String { title ?? kind.label }
}

/// Metadata on a turn's opening entry. A retry is a new attempt. A response
/// to an approval continues the existing attempt, including elapsed time.
package struct TurnRecord: Equatable {
    package enum Outcome: Equatable {
        case running, completed, failed
        case stopped(notice: UUID)
    }

    var outcome: Outcome
    var started: Date?
    var elapsed: Int?

    package init(outcome: Outcome, started: Date? = nil, elapsed: Int? = nil) {
        self.outcome = outcome
        self.started = started
        self.elapsed = elapsed
    }

    static func duration(_ seconds: Int) -> String {
        let t = max(0, seconds)
        var parts = [String]()
        if t >= 3600 { parts.append("\(t / 3600)h") }
        if t >= 60 { parts.append("\((t / 60) % 60)m") }
        parts.append("\(t % 60)s")
        return parts.joined(separator: " ")
    }

    mutating func finish(_ result: Outcome, at time: Date) {
        guard outcome == .running else { return }
        outcome = result
        elapsed = started.map { max(0, Int(time.timeIntervalSince($0))) }
    }
}

extension Conversation {
    var turnStart: Int? {
        entries.lastIndex(where: \.startsTurn)
    }

    mutating func endCompaction() {
        guard case .work(.compaction(.running)) = entries.last?.block else { return }
        entries[entries.count - 1].block = .work(.compaction(.dismissed))
        workRevision &+= 1
    }

    package mutating func finishTurn(_ outcome: TurnRecord.Outcome, at time: Date = Date()) {
        endCompaction()
        if let index = turnStart { entries[index].turn?.finish(outcome, at: time) }
    }

    /// Results replace the matching item in its original position. IDs may
    /// repeat in a different turn. Never move a call to the end on completion.
    mutating func receive(_ work: CodexWork, id: UUID) {
        let start = turnStart ?? entries.startIndex
        if let index = entries[start...].lastIndex(where: { $0.id == id }) {
            guard case .work = entries[index].block else { return }
            guard entries[index].block != .work(work) else { return }
            entries[index].block = .work(work)
            workRevision &+= 1
        } else {
            endCompaction()
            entries.append(Entry(.work(work), id: id))
        }
    }
}
