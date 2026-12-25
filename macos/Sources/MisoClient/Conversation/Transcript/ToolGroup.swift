import Foundation

/// A group covers one uninterrupted run. Each item keeps its own identity
/// even if the provider updates the title or adds a result to the first call.
struct ToolGroup {
    var members: [(id: UUID, call: ToolCall)] = []

    func accepts(_ call: ToolCall) -> Bool {
        guard let first = members.first?.call else { return true }
        return first.group == call.group && (first.kind.images == nil) == (call.kind.images == nil)
    }

    var images: [ViewedImage]? {
        guard members.first?.call.kind.images != nil else { return nil }
        return members.flatMap { $0.call.kind.images ?? [] }
    }

    var summary: (title: String, symbol: String) {
        guard let first = members.first?.call else { return ("", "wrench") }
        if let title = members.lazy.compactMap({ $0.call.groupTitle }).first {
            return (title, first.kind.symbol)
        }
        if members.count == 1 { return (first.label, first.kind.symbol) }

        var reads = Set<String>()
        var edits = Set<String>()
        var web = 0
        var searches = 0
        var commands = 0
        var other = 0
        var phrases: [(String, String)] = []
        for (_, call) in members {
            switch call.kind {
            case .searchWeb: web += 1
            case .searchFiles: searches += 1
            case .read(let file): reads.insert(file)
            case .edit(let file): edits.insert(file)
            case .command: commands += 1
            case .integration, .computer:
                if !phrases.contains(where: { $0.0 == call.kind.label }) {
                    phrases.append((call.kind.label, call.kind.symbol))
                }
            case .other: other += 1
            case .images: break
            }
        }
        if web > 0 {
            let suffix = web == 1 ? "" : " \(web) times"
            phrases.append(("Searched the web" + suffix, "magnifyingglass"))
        }
        if searches > 0 { phrases.append(("Searched files", "magnifyingglass")) }
        if !reads.isEmpty {
            phrases.append(("Read \(reads.count) \(reads.count == 1 ? "file" : "files")", "book"))
        }
        if !edits.isEmpty {
            phrases.append(("Edited \(edits.count) \(edits.count == 1 ? "file" : "files")", "pencil"))
        }
        if commands > 0 {
            phrases.append(("Ran \(commands) \(commands == 1 ? "command" : "commands")", "terminal"))
        }
        if other > 0 { phrases.append(("\(other) \(other == 1 ? "tool call" : "tool calls")", "wrench")) }
        guard let (title, symbol) = phrases.first else { return (first.label, first.kind.symbol) }
        let suffix = phrases.dropFirst().map { label, _ in
            ", " + label.prefix(1).lowercased() + label.dropFirst()
        }.joined()
        return (title + suffix, symbol)
    }
}
