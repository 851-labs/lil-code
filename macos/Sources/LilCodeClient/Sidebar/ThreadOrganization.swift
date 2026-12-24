import Foundation

package struct ThreadSection: Identifiable, Equatable {
    package let id: UUID
    var name: String

    package init(id: UUID, name: String) {
        self.id = id
        self.name = name
    }

    static func cleaned(_ raw: String, limit: Int) -> String? {
        let name = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name.unicodeScalars.count <= limit,
            name.rangeOfCharacter(from: .controlCharacters.union(.newlines)) == nil
        else { return nil }
        return name
    }

    static func validName(_ raw: String, among sections: [Self], excluding id: UUID? = nil) -> String? {
        guard let name = cleaned(raw, limit: 120),
            !sections.contains(where: {
                $0.id != id && $0.name.localizedCaseInsensitiveCompare(name) == .orderedSame
            })
        else { return nil }
        return name
    }
}

/// UI actions use per-window IDs. Only the current reader may resolve them.
package enum ThreadOrganization {
    case create(ThreadSection, moving: UUID? = nil)
    case rename(UUID, String)
    case reorder(UUID, by: Int)
    case remove(UUID)
    case title(UUID, String)
    case move(UUID, to: UUID?, before: UUID? = nil)
    case insertPinned(UUID, before: UUID?)
    case pin(UUID, Bool)
    case archive(UUID, Bool)

    @MainActor func changes(using connection: WindowConnection, sections: [ThreadSection]) -> [SidebarEdit] {
        func place(_ id: UUID, in destination: SidebarEdit.Destination, before: UUID?) -> [SidebarEdit] {
            guard let thread = connection.serverID(for: id) else { return [] }
            let anchor = before.flatMap { connection.serverID(for: $0) }
            guard before == nil || anchor != nil else { return [] }
            return [.place(thread, destination, before: anchor)]
        }
        switch self {
        case .create(let draft, let moving):
            guard let name = ThreadSection.validName(draft.name, among: sections) else { return [] }
            let section = "new-" + draft.id.uuidString
            let create = SidebarEdit.create(id: section, name: name)
            guard let moving else { return [create] }
            let move = place(moving, in: .section(section), before: nil)
            return move.isEmpty ? [] : [create] + move
        case .rename(let id, let raw):
            guard let name = ThreadSection.validName(raw, among: sections, excluding: id),
                let key = connection.sectionID(for: id)
            else { return [] }
            return [.rename(key, name)]
        case .reorder(let id, let step):
            guard step == 1 || step == -1, let index = sections.firstIndex(where: { $0.id == id }),
                sections.indices.contains(index + step), let key = connection.sectionID(for: id)
            else { return [] }
            let next = step == -1 ? index - 1 : index + 2
            if next == sections.count { return [.reorder(key, before: nil)] }
            guard let anchor = connection.sectionID(for: sections[next].id) else { return [] }
            return [.reorder(key, before: anchor)]
        case .remove(let id):
            guard let key = connection.sectionID(for: id) else { return [] }
            return [.remove(key)]
        case .title(let id, let raw):
            guard let key = connection.serverID(for: id), let title = ThreadSection.cleaned(raw, limit: 200) else {
                return []
            }
            return [.title(key, title)]
        case .move(let id, let section, let anchor):
            guard let section else { return place(id, in: .ungrouped, before: anchor) }
            guard let key = connection.sectionID(for: section) else { return [] }
            return place(id, in: .section(key), before: anchor)
        case .insertPinned(let id, let anchor):
            return place(id, in: .pinned, before: anchor)
        case .pin(let id, let value):
            guard let key = connection.serverID(for: id) else { return [] }
            return [.pin(key, value)]
        case .archive(let id, let value):
            guard let key = connection.serverID(for: id) else { return [] }
            return [.archive(key, value)]
        }
    }

    func apply(threads: inout [Conversation], sections: inout [ThreadSection]) -> Bool {
        switch self {
        case .create(let section, let moving):
            guard !sections.contains(where: { $0.id == section.id }),
                let name = ThreadSection.validName(section.name, among: sections)
            else { return false }
            if let moving {
                guard let i = threads.firstIndex(where: { $0.id == moving }), !threads[i].archived else {
                    return false
                }
                threads[i].sectionID = section.id
                threads[i].sectionPosition = 0
                threads[i].pinned = false
                threads[i].pinnedPosition = nil
            }
            sections.append(ThreadSection(id: section.id, name: name))
        case .rename(let id, let raw):
            guard let i = sections.firstIndex(where: { $0.id == id }),
                let name = ThreadSection.validName(raw, among: sections, excluding: id)
            else { return false }
            sections[i].name = name
        case .reorder(let id, let step):
            guard step == 1 || step == -1, let i = sections.firstIndex(where: { $0.id == id }),
                sections.indices.contains(i + step)
            else { return false }
            sections.swapAt(i, i + step)
        case .remove(let id):
            guard let i = sections.firstIndex(where: { $0.id == id }) else { return false }
            sections.remove(at: i)
            for j in threads.indices where threads[j].sectionID == id {
                threads[j].sectionID = nil
                threads[j].sectionPosition = nil
            }
        case .title(let id, let raw):
            guard let index = threads.firstIndex(where: { $0.id == id }),
                let title = ThreadSection.cleaned(raw, limit: 200)
            else { return false }
            threads[index].title = title
        case .move(let id, let section, let anchor):
            guard let i = threads.firstIndex(where: { $0.id == id }), !threads[i].archived,
                section == nil || sections.contains(where: { $0.id == section })
            else { return false }
            if section == nil {
                guard anchor == nil else { return false }
                threads[i].sectionPosition = nil
                threads[i].pinnedPosition = nil
                threads[i].pinned = false
            } else if !Self.place(i, before: anchor, pinned: false, section: section, threads: &threads) {
                return false
            }
            threads[i].sectionID = section
        case .insertPinned(let id, let anchor):
            guard let i = threads.firstIndex(where: { $0.id == id }), !threads[i].archived else { return false }
            return Self.place(i, before: anchor, pinned: true, section: nil, threads: &threads)
        case .pin(let id, let pinned):
            guard let i = threads.firstIndex(where: { $0.id == id }), !threads[i].archived,
                threads[i].pinned != pinned
            else { return false }
            if pinned { return Self.place(i, before: nil, pinned: true, section: nil, threads: &threads) }
            threads[i].pinned = false
            threads[i].pinnedPosition = nil
        case .archive(let id, let archived):
            guard let i = threads.firstIndex(where: { $0.id == id }), threads[i].phase.canSend,
                !threads[i].needsReview,
                threads[i].archived != archived
            else { return false }
            threads[i].archived = archived
        }
        return true
    }
    private static func place(
        _ source: Int, before: UUID?, pinned: Bool, section: UUID?, threads: inout [Conversation]
    ) -> Bool {
        let rank = pinned ? \Conversation.pinnedPosition : \Conversation.sectionPosition
        // Include temporarily hidden members in the order but never use one as a drop target.
        var order = threads.indices.filter {
            $0 != source && (pinned ? threads[$0].pinned : threads[$0].sectionID == section)
        }.sorted { (threads[$0][keyPath: rank] ?? .max) < (threads[$1][keyPath: rank] ?? .max) }
        if let before {
            guard let target = order.firstIndex(where: { threads[$0].id == before }),
                !threads[order[target]].archived, threads[order[target]].pinned == pinned
            else { return false }
            order.insert(source, at: target)
        } else {
            order.append(source)
        }
        threads[source].pinned = pinned
        if !pinned { threads[source].pinnedPosition = nil }
        for (position, index) in order.enumerated() { threads[index][keyPath: rank] = position }
        return true
    }
}
