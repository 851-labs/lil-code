import Foundation

/// A single, ordered index of the summaries visible to this profile. The
/// editor still needs the conversation's own authorization to act on it.
package struct ConversationDirectory: Equatable, Sendable {
    package struct Entry: Equatable, Sendable {
        package let id: String
        package let ownerID: String
        package let host: String
        package let projectID: String?
        package let project: String
        package let accountID: String?
        package let provider: String
        package let canResume: Bool
        package var title: String
        package var archived: Bool
        package let updatedAt: UInt64
        package let working: Bool
        package let waiting: Bool
        package let worktree: Bool

        package init(
            id: String, ownerID: String, host: String, projectID: String?, project: String,
            accountID: String?, provider: String, canResume: Bool, title: String, archived: Bool,
            updatedAt: UInt64, working: Bool, waiting: Bool, worktree: Bool
        ) {
            self.id = id
            self.ownerID = ownerID
            self.host = host
            self.projectID = projectID
            self.project = project
            self.accountID = accountID
            self.provider = provider
            self.canResume = canResume
            self.title = title
            self.archived = archived
            self.updatedAt = updatedAt
            self.working = working
            self.waiting = waiting
            self.worktree = worktree
        }
    }

    package struct Section: Equatable, Sendable {
        package let id: String
        package var name: String
        package var members: [String]

        package init(id: String, name: String, members: [String]) {
            self.id = id
            self.name = name
            self.members = members
        }
    }

    package let deviceID: String
    package let readerID: String
    package var grouping: SidebarGrouping
    package var pinned: [String]
    package var sections: [Section]
    package var entries: [String: Entry]
    package var order: [String]

    package init(
        deviceID: String, readerID: String, grouping: SidebarGrouping, pinned: [String],
        sections: [Section], entries: [Entry]
    ) {
        self.deviceID = deviceID
        self.readerID = readerID
        self.grouping = grouping
        let index = Dictionary(uniqueKeysWithValues: entries.map { ($0.id, $0) })
        self.entries = index
        order = entries.map(\.id)
        // A list and a layout can straddle an insert or a deletion.
        self.pinned = pinned.filter { index[$0] != nil }
        self.sections = sections.map {
            Section(id: $0.id, name: $0.name, members: $0.members.filter { index[$0] != nil })
        }
    }
}
