import Foundation

struct ThreadSection: Identifiable, Equatable {
    let id: UUID
    var name: String

    static func validName(_ raw: String, among sections: [Self], excluding id: UUID? = nil) -> String? {
        let name = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, !name.contains(where: \.isNewline),
            !sections.contains(where: {
                $0.id != id && $0.name.localizedCaseInsensitiveCompare(name) == .orderedSame
            })
        else { return nil }
        return name
    }
}

/// Organization is local to one simulated session. Pinning and archiving
/// leave the original section intact so restoring a thread is reversible.
enum ThreadOrganization {
    case create(ThreadSection, moving: UUID? = nil)
    case rename(UUID, String)
    case reorder(UUID, by: Int)
    case remove(UUID)
    case move(UUID, to: UUID?)
    case pin(UUID, Bool)
    case archive(UUID, Bool)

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
                threads[i].pinned = false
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
            for j in threads.indices where threads[j].sectionID == id { threads[j].sectionID = nil }
        case .move(let id, let section):
            guard let i = threads.firstIndex(where: { $0.id == id }), !threads[i].archived,
                section == nil || sections.contains(where: { $0.id == section })
            else { return false }
            threads[i].sectionID = section
            threads[i].pinned = false
        case .pin(let id, let pinned):
            guard let i = threads.firstIndex(where: { $0.id == id }), !threads[i].archived else { return false }
            threads[i].pinned = pinned
        case .archive(let id, let archived):
            guard let i = threads.firstIndex(where: { $0.id == id }), threads[i].phase.canSend,
                threads[i].archived != archived
            else { return false }
            threads[i].archived = archived
        }
        return true
    }
}
