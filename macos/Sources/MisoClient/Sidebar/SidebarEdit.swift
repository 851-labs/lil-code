import Foundation

/// Only IDs from the current reader are valid here. No edit changes the
/// project, host, account, permissions or execution state of a conversation.
package enum SidebarEdit: Sendable, Equatable {
    package enum Destination: Sendable, Equatable {
        case ungrouped
        case pinned
        case section(String)
    }

    case group(SidebarGrouping)
    case create(id: String, name: String)
    case rename(String, String)
    case reorder(String, before: String?)
    case remove(String)
    case title(String, String)
    case pin(String, Bool)
    case archive(String, Bool)
    case place(String, Destination, before: String?)

    /// Rebase subsequent edits on the ID returned by section.create. Thread
    /// IDs and section IDs occupy separate namespaces.
    package func resolving(_ temporary: String, to id: String) -> Self {
        func section(_ value: String) -> String { value == temporary ? id : value }
        switch self {
        case .rename(let key, let name): return .rename(section(key), name)
        case .remove(let key): return .remove(section(key))
        case .reorder(let key, let before): return .reorder(section(key), before: before.map(section))
        case .place(let thread, .section(let key), let before):
            return .place(thread, .section(section(key)), before: before)
        default: return self
        }
    }
}

extension ConversationDirectory {
    /// Apply a single validated edit. A missing insertion anchor must not
    /// silently turn a move into an append. Pinning and archiving mask an
    /// existing membership until the next authoritative directory arrives.
    @discardableResult
    package mutating func apply(_ edit: SidebarEdit) -> Bool {
        switch edit {
        case .group(let value):
            grouping = value
        case .create(let id, let name):
            guard !id.isEmpty, !sections.contains(where: { $0.id == id }),
                validSectionName(name, except: nil)
            else { return false }
            sections.append(.init(id: id, name: name, members: []))
        case .rename(let id, let name):
            guard let index = sections.firstIndex(where: { $0.id == id }),
                validSectionName(name, except: id)
            else { return false }
            sections[index].name = name
        case .reorder(let id, let before):
            guard let index = sections.firstIndex(where: { $0.id == id }), before != id,
                let target = insertionPoint(before, in: sections.map(\.id))
            else { return false }
            let section = sections.remove(at: index)
            sections.insert(section, at: target > index ? target - 1 : target)
        case .remove(let id):
            guard let index = sections.firstIndex(where: { $0.id == id }) else { return false }
            sections.remove(at: index)
        case .title(let id, let title):
            guard entries[id] != nil, ThreadSection.cleaned(title, limit: 200) == title else { return false }
            entries[id]?.title = title
        case .archive(let id, let archived):
            guard let entry = entries[id], !entry.working, !entry.waiting else { return false }
            entries[id]?.archived = archived
        case .pin(let id, let value):
            guard entries[id]?.archived == false else { return false }
            if value {
                if !pinned.contains(id) { pinned.append(id) }
            } else {
                pinned.removeAll { $0 == id }
            }
        case .place(let id, let destination, let before):
            guard entries[id]?.archived == false, id != before else { return false }
            if let before, entries[before]?.archived != false { return false }
            switch destination {
            case .pinned:
                var order = pinned.filter { $0 != id }
                guard let target = insertionPoint(before, in: order) else { return false }
                order.insert(id, at: target)
                pinned = order
            case .section(let section):
                guard let index = sections.firstIndex(where: { $0.id == section }),
                    before.map({ !pinned.contains($0) }) ?? true
                else { return false }
                var order = sections[index].members.filter { $0 != id }
                guard let target = insertionPoint(before, in: order) else { return false }
                order.insert(id, at: target)
                clearPlacement(of: id)
                sections[index].members = order
            case .ungrouped:
                guard before == nil else { return false }
                clearPlacement(of: id)
            }
        }
        return true
    }

    private func validSectionName(_ name: String, except id: String?) -> Bool {
        ThreadSection.cleaned(name, limit: 120) == name
            && !sections.contains { $0.id != id && $0.name.localizedCaseInsensitiveCompare(name) == .orderedSame }
    }

    private func insertionPoint(_ before: String?, in order: [String]) -> Int? {
        guard let before else { return order.endIndex }
        return order.firstIndex(of: before)
    }

    private mutating func clearPlacement(of id: String) {
        pinned.removeAll { $0 == id }
        for index in sections.indices where sections[index].members.contains(id) {
            sections[index].members.removeAll { $0 == id }
        }
    }
}
