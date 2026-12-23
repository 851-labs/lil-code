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

enum SidebarGroup: Hashable {
    case pinned
    case custom(UUID)
    case main, archived
    case project(String)
    case host(Host)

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
    var host: Host?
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
        let state = subtitle.hasPrefix(status.rawValue) ? "" : status.rawValue
        return [title, harness, state, subtitle, detail, host?.rawValue ?? "", archived ? "Archived" : ""]
            .filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

struct SidebarLayout {
    var grouping = SidebarGrouping.project
    var properties: Set<SidebarProperty> = [.host, .timestamp, .status, .project, .worktree]
    var collapsed: Set<SidebarGroup>

    init(projects: [String]) {
        collapsed = [.archived]
        collapsed.formUnion(projects.dropFirst(2).map { .project($0) })
    }

    func parent(of thread: Conversation) -> SidebarGroup {
        if thread.archived { return .archived }
        if thread.pinned { return .pinned }
        if let id = thread.sectionID { return .custom(id) }
        switch grouping {
        case .none: return .main
        case .project: return .project(thread.project)
        case .host: return .host(thread.draft.identity.host)
        }
    }

    mutating func reveal(_ thread: Conversation) {
        let group = parent(of: thread)
        collapsed.remove(group)
        if !group.isSection { collapsed.remove(.main) }
    }

    @MainActor func rows(for model: ConversationModel) -> [SidebarRow] {
        let groups = Dictionary(grouping: model.threads, by: parent(of:))
        var rows: [SidebarRow] = []
        func add(_ group: SidebarGroup, _ title: String, _ symbol: String = "") {
            let open = !collapsed.contains(group)
            rows.append(SidebarRow(item: .group(group), title: title, symbol: symbol, expanded: open))
            for thread in groups[group, default: []] {
                // Don't strand a pending approval behind a folded project.
                if !open && (group.isSection || thread.phase == .idle) { continue }
                rows.append(row(for: thread, in: group, connected: model.connection != nil))
            }
        }

        if groups[.pinned] != nil { add(.pinned, "Pinned") }
        for section in model.sections { add(.custom(section.id), section.name) }
        if model.connection != nil && groups[.main] == nil { return rows }
        add(.main, grouping.heading)
        if !collapsed.contains(.main) {
            switch grouping {
            case .none: break
            case .project:
                for name in model.projects { add(.project(name), name, "folder") }
            case .host:
                for host in Host.allCases { add(.host(host), host.rawValue, host.symbol) }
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
        let host = thread.draft.identity.host
        var row = SidebarRow(
            item: .thread(thread.id), title: thread.title, harness: thread.draft.identity.provider)
        row.archived = thread.archived
        row.pinned = thread.pinned
        row.indented = !group.isSection
        var details: [String] = []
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
            details.append(row.status.rawValue)
        }
        if properties.contains(.project), group != .project(thread.project) { details.append(thread.project) }
        if properties.contains(.branch) { details.append(thread.draft.branch) }
        if properties.contains(.worktree), thread.draft.location == .worktree {
            details.append(connected ? "Worktree" : thread.project + "-demo")
        }
        if properties.contains(.host), group != .host(host) { row.host = host }
        row.detail = timestamp(for: thread)
        row.subtitle = details.joined(separator: " · ")
        return row
    }
}

extension Host {
    var symbol: String { self == .mac ? "laptopcomputer" : "macmini" }
}
