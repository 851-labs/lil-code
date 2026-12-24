import Foundation

enum Location: String, CaseIterable {
    case local = "Local"
    case worktree = "New Worktree"
}

package enum Access: String, CaseIterable, Sendable {
    case none = "No project access"
    case readOnly = "Read only"
    case ask = "Ask before edits and commands"
}

struct Draft {
    /// Typing, sending and recovering a draft must agree about whitespace.
    /// Stop at the first visible scalar without copying a long message.
    static func hasMessage(_ text: String) -> Bool {
        let whitespace = CharacterSet.whitespacesAndNewlines
        return text.unicodeScalars.contains { !whitespace.contains($0) }
    }

    var text = ""
    var location = Location.local
    var branch = "main"
    var access = Access.none
    var identity = Identity(accountID: "work", provider: "Codex", host: .mac, model: "Standard")

    var input: ConnectedState.Input {
        .init(text: text, worktree: location == .worktree, base: branch, access: access)
    }
}

struct Approval: Equatable, Identifiable {
    var id = UUID()
    let action: String
    let folder: String
    var serverID: String?
    var details: String?

    /// Consent applies to the exact bytes shown in the sheet. Swift string
    /// equality also accepts canonically equivalent spellings.
    static func == (lhs: Self, rhs: Self) -> Bool {
        func matches(_ a: String?, _ b: String?) -> Bool {
            switch (a, b) {
            case (nil, nil): true
            case (.some(let a), .some(let b)): a.utf8.elementsEqual(b.utf8)
            default: false
            }
        }
        return lhs.id == rhs.id && matches(lhs.serverID, rhs.serverID) && matches(lhs.details, rhs.details)
            && lhs.action.utf8.elementsEqual(rhs.action.utf8) && lhs.folder.utf8.elementsEqual(rhs.folder.utf8)
    }
}

enum Block: Equatable {
    case prompt(String)
    case reply(String)
    case code(file: String, source: String)
    case activity(summary: String, detail: String)
    case status(String)
    case work(CodexWork)
}

struct Entry: Identifiable {
    let id: UUID
    var block: Block
    var turn: TurnRecord?
    init(_ block: Block, id: UUID = UUID(), turn: TurnRecord? = nil) {
        self.id = id
        self.block = block
        self.turn = turn
    }
}

enum Phase: Equatable {
    case idle, streaming
    case waiting(Approval)
    case failed(String)

    var canSend: Bool {
        switch self {
        case .idle, .failed: return true
        case .waiting, .streaming: return false
        }
    }
}

struct Conversation: Identifiable {
    var id = UUID()
    let project: String
    var title: String
    var age = "now"
    var pinned = false
    var sectionID: UUID?
    var archived = false
    var directoryEntry: ConversationDirectory.Entry?
    // Pinning changes visibility without discarding the thread's place in its section.
    var pinnedPosition: Int?
    var sectionPosition: Int?
    var sidebarPosition: Int? { pinned ? pinnedPosition : sectionPosition }
    var draft = Draft()
    var entries: [Entry] = []
    var workRevision: UInt64 = 0
    var phase = Phase.idle
    var unread = false
    var submitted: Draft?
    var changes: [FileChange] = []
    var reviewNotice: String?
    var needsReview = false

}

struct Turn {
    let threadID: UUID
    let project: String
    let input: Draft
    let decision: (Approval, Bool)?
}

enum Event {
    case append(Block)
    case work(UUID, CodexWork)
    case delta(String)
    case request(Approval)
    case change(FileChange)
    case failed(String)
    case finished
}

@MainActor protocol ConversationSamples {
    var projects: [String] { get }
    func branches(in project: String) -> [String]
    var history: [Conversation] { get }
    var accounts: [Account] { get }
    func run(_ turn: Turn) -> AsyncStream<Event>
}
