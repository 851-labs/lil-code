import Foundation

package enum SidebarGrouping: String, CaseIterable, Sendable {
    case none = "None"
    case project = "Project"
    case host = "Host"

    var heading: String {
        switch self {
        case .none: "Threads"
        case .project: "Projects"
        case .host: "Hosts"
        }
    }
}

enum SidebarProperty: String, CaseIterable {
    case host = "Host"
    case timestamp = "Timestamp"
    case status = "Status"
    case project = "Project"
    case branch = "Branch"
    case worktree = "Worktree"
}

package enum SidebarGroup: Hashable {
    case pinned
    case custom(UUID)
    case main, archived
    case project(String?)
    case host(String)

    var keepsMemberOrder: Bool {
        switch self {
        case .pinned, .custom: true
        default: false
        }
    }

    var isSection: Bool {
        switch self {
        case .project, .host: false
        default: true
        }
    }
}

/// Everything needed to render a row. A streaming text delta has no effect
/// on the list unless a visible property, position or selection changes.
struct SidebarRow: Equatable {
    enum Item: Hashable {
        case group(SidebarGroup)
        case thread(UUID)
    }
    enum Status: String {
        case normal = ""
        case streaming = "Working"
        case approval = "Needs approval"
        case failure = "Failed"
        case draft = "Draft"
        case unread = "Unread"
    }

    let item: Item
    let title: String
    var symbol = ""
    var harness = ""
    var subtitle = ""
    var status = Status.normal
    var detail = ""
    var host: String?
    var expanded = false
    var indented = false
    var archived = false
    var pinned = false

    var isHeading: Bool {
        if case .group(let group) = item { return group.isSection }
        return false
    }
    var height: CGFloat {
        if isHeading { return 32 }
        return subtitle.isEmpty ? 27 : 41
    }
    var canArchive: Bool { status != .approval && status != .streaming }
    var help: String {
        if case .group = item { return (expanded ? "Collapse " : "Expand ") + title }
        var result = title
        if !harness.isEmpty { result += ", " + harness }
        if status != .normal && !subtitle.hasPrefix(status.rawValue) { result += ", " + status.rawValue }
        if !subtitle.isEmpty { result += ", " + subtitle }
        if !detail.isEmpty { result += ", " + detail }
        if let host, !host.isEmpty { result += ", " + host }
        if archived { result += ", Archived" }
        return result
    }
}

struct SidebarLayout {
    var grouping = SidebarGrouping.none
    var properties: Set<SidebarProperty> = [.host, .timestamp, .status, .project, .worktree]
    var collapsed: Set<SidebarGroup> = [.archived]

    func parent(of thread: Conversation) -> SidebarGroup {
        if thread.archived { return .archived }
        if thread.pinned { return .pinned }
        if let id = thread.sectionID { return .custom(id) }
        switch grouping {
        case .none: return .main
        case .project:
            if let entry = thread.directoryEntry { return .project(entry.projectID) }
            return .project(thread.project == "No Project" ? nil : thread.project)
        case .host: return .host(thread.directoryEntry?.ownerID ?? thread.draft.identity.host.rawValue)
        }
    }

    mutating func reveal(_ thread: Conversation) {
        let group = parent(of: thread)
        collapsed.remove(group)
        if !group.isSection { collapsed.remove(.main) }
    }

    @MainActor func rows(for model: ConversationModel, includingDropTargets: Bool = false) -> [SidebarRow] {
        let threads = model.threads
        var groups: [SidebarGroup: [Int]] = [:]
        var subgroups: [SidebarGroup] = []
        for i in threads.indices {
            let group = parent(of: threads[i])
            if !group.isSection && groups[group] == nil { subgroups.append(group) }
            groups[group, default: []].append(i)
        }

        var rows: [SidebarRow] = []
        rows.reserveCapacity(threads.count + groups.count + model.sections.count)
        func add(_ group: SidebarGroup, _ title: String, _ symbol: String = "") {
            let open = !collapsed.contains(group)
            rows.append(SidebarRow(item: .group(group), title: title, symbol: symbol, expanded: open))
            guard open || !group.isSection, var indices = groups[group] else { return }
            if group.keepsMemberOrder {
                indices.sort { (threads[$0].sidebarPosition ?? .max) < (threads[$1].sidebarPosition ?? .max) }
            }
            for index in indices {
                // Pending approvals stay reachable when a folder or host is folded.
                if !open, !threads[index].needsReview {
                    guard case .waiting = threads[index].phase else { continue }
                }
                rows.append(row(for: threads[index], in: group, connected: model.connection != nil))
            }
        }

        if includingDropTargets || groups[.pinned] != nil { add(.pinned, "Pinned") }
        for section in model.sections { add(.custom(section.id), section.name) }
        if includingDropTargets || groups[.main] != nil || !subgroups.isEmpty { add(.main, grouping.heading) }
        if !collapsed.contains(.main), !subgroups.isEmpty {
            let folders = model.connection?.state.projects ?? []
            var byName: [String: [String?]] = [:]
            for group in subgroups {
                if case .project(let id) = group, let index = groups[group]?.first {
                    byName[threads[index].project, default: []].append(id)
                }
            }
            for group in subgroups {
                guard let index = groups[group]?.first else { continue }
                let first = threads[index]
                switch group {
                case .project(let id):
                    var name = first.project
                    if let peers = byName[name], peers.count > 1 {
                        let paths = folders.filter { peers.contains($0.id) }
                        if let folder = paths.first(where: { $0.id == id }) {
                            name +=
                                " · " + ConnectedState.Project.parent(of: folder.path, among: paths.map(\.path))
                        } else if let offset = peers.firstIndex(of: id) {
                            name += " · \(offset + 1)"
                        }
                    }
                    add(group, name, "folder")
                case .host:
                    let name = first.directoryEntry?.host ?? first.draft.identity.host.rawValue
                    add(group, name, Host(rawValue: name)?.symbol ?? "desktopcomputer")
                default: break
                }
            }
        }
        if groups[.archived] != nil { add(.archived, "Archived") }
        return rows
    }

    func timestamp(for thread: Conversation) -> String {
        guard properties.contains(.timestamp), thread.phase == .idle, !thread.unread, thread.draft.text.isEmpty
        else { return "" }
        return thread.age
    }

    private func row(for thread: Conversation, in group: SidebarGroup, connected: Bool) -> SidebarRow {
        let host = thread.directoryEntry?.host ?? thread.draft.identity.host.rawValue
        var row = SidebarRow(
            item: .thread(thread.id), title: thread.title,
            harness: thread.directoryEntry?.provider ?? thread.draft.identity.provider)
        row.archived = thread.archived
        row.pinned = thread.pinned
        row.indented = !group.isSection
        func append(_ value: String) {
            if !row.subtitle.isEmpty { row.subtitle += " · " }
            row.subtitle += value
        }
        switch thread.phase {
        case .streaming:
            row.status = .streaming
            row.symbol = "waveform"
        case .waiting,
            .idle where thread.needsReview:
            row.status = .approval
            row.symbol = "exclamationmark.bubble"
        case .failed:
            row.status = .failure
            row.symbol = "exclamationmark.triangle"
        case .idle where !thread.draft.text.isEmpty:
            row.status = .draft
            row.symbol = "pencil"
        case .idle where thread.unread:
            row.status = .unread
            row.symbol = "circle.fill"
        case .idle: break
        }
        if properties.contains(.status), row.status != .normal, row.status != .unread {
            append(row.status.rawValue)
        }
        if properties.contains(.project), group.isSection || grouping != .project, thread.project != "No Project" {
            append(thread.project)
        }
        if properties.contains(.branch) { append(thread.draft.branch) }
        if properties.contains(.worktree), thread.draft.location == .worktree {
            append(connected ? "Worktree" : thread.project + "-demo")
        }
        if properties.contains(.host), group.isSection || grouping != .host {
            row.host = host
            if connected, host != Host.mac.rawValue { append(host) }
        }
        row.detail = timestamp(for: thread)
        return row
    }
}

extension Host {
    var symbol: String { self == .mac ? "laptopcomputer" : "macmini" }
}
