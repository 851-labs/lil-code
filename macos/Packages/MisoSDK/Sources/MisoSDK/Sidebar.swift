import Foundation

extension MisoAPI {
    public enum Grouping: String, Sendable {
        case none, project, host
    }

    public struct Sidebar: Equatable, Sendable {
        public struct Section: Equatable, Sendable {
            public let id: String
            public let name: String
            public let threadIDs: [String]
        }

        public let grouping: Grouping
        public let pinned: [String]
        public let sections: [Section]
    }

    /// The pin order and section membership are independent. Keep both so an
    /// unpin can reveal the original section, including after a reconnect.
    public func readSidebar() async throws -> Sidebar {
        let state = try await Self.perform {
            try await client.sidebarRead(body: .json(.init())).ok.body.json
        }
        return try Self.sidebar(state)
    }

    static func sidebar(_ state: Components.Schemas.SidebarReadResult) throws -> Sidebar {
        guard let grouping = Grouping(rawValue: state.groupBy),
            Set(state.pinnedThreadIds).count == state.pinnedThreadIds.count,
            state.pinnedThreadIds.allSatisfy({ Self.hasReadIDs($0) })
        else { throw Failure.invalidResponse }
        var ids = Set<String>()
        var members = Set<String>()
        let sections = try state.sections.map { section in
            guard Self.hasReadIDs(section.sectionId, section.name), ids.insert(section.sectionId).inserted,
                section.threadIds.allSatisfy({ Self.hasReadIDs($0) && members.insert($0).inserted })
            else { throw Failure.invalidResponse }
            return Sidebar.Section(id: section.sectionId, name: section.name, threadIDs: section.threadIds)
        }
        return Sidebar(grouping: grouping, pinned: state.pinnedThreadIds, sections: sections)
    }

    public enum Placement: Equatable, Sendable {
        case section(String, before: String?)
        case pinned(before: String?)
        case ungrouped
    }

    public enum ThreadChange: Equatable, Sendable {
        case pin(Bool)
        case archive(Bool)
        case title(String)
        case place(Placement)
    }

    public enum SidebarChange: Equatable, Sendable {
        case group(Grouping)
        case rename(String, name: String)
        case move(String, before: String?)
        case delete(String)
        case thread(String, ThreadChange)
    }

    public func prepareSectionCreate(requestID: String = UUID().uuidString, name: String) throws
        -> PreparedMutation<String>
    {
        let input = Components.Schemas.SectionCreateInput(
            name: try Self.checkedName(name, limit: 120), requestId: requestID)
        return try prepare(requestID, Operations.SectionCreate.id, input) { client, input in
            let id = try await client.sectionCreate(body: .json(input)).ok.body.json.sectionId
            guard Self.hasReadIDs(id) else { throw Failure.invalidResponse }
            return id
        }
    }

    /// These mutations can only use the caller's scoped transport. Retry with
    /// the original request ID and insertion anchor after an uncertain reply.
    public func prepareSidebarChange(requestID: String = UUID().uuidString, _ change: SidebarChange) throws
        -> PreparedMutation<Void>
    {
        switch change {
        case .group(let value):
            guard let group = Components.Schemas.SidebarGroupInputGrouping(rawValue: value.rawValue)
            else { throw Failure.invalidRequest }
            let input = Components.Schemas.SidebarGroupInput(groupBy: group, requestId: requestID)
            return try prepare(requestID, Operations.SidebarGroup.id, input) { client, input in
                guard try await client.sidebarGroup(body: .json(input)).ok.body.json.ok
                else { throw Failure.invalidResponse }
            }
        case .rename(let id, let name):
            guard Self.hasReadIDs(id) else { throw Failure.invalidRequest }
            let input = Components.Schemas.SectionRenameInput(
                name: try Self.checkedName(name, limit: 120), requestId: requestID, sectionId: id)
            return try prepare(requestID, Operations.SectionRename.id, input) { client, input in
                guard try await client.sectionRename(body: .json(input)).ok.body.json.ok
                else { throw Failure.invalidResponse }
            }
        case .move(let id, let before):
            guard Self.hasReadIDs(id, before), id != before else { throw Failure.invalidRequest }
            let input = Components.Schemas.SectionMoveInput(
                beforeSectionId: before, requestId: requestID, sectionId: id)
            return try prepare(requestID, Operations.SectionMove.id, input) { client, input in
                guard try await client.sectionMove(body: .json(input)).ok.body.json.ok
                else { throw Failure.invalidResponse }
            }
        case .delete(let id):
            guard Self.hasReadIDs(id) else { throw Failure.invalidRequest }
            let input = Components.Schemas.SectionDeleteInput(requestId: requestID, sectionId: id)
            return try prepare(requestID, Operations.SectionDelete.id, input) { client, input in
                guard try await client.sectionDelete(body: .json(input)).ok.body.json.ok
                else { throw Failure.invalidResponse }
            }
        case .thread(let id, let update):
            guard Self.hasReadIDs(id) else { throw Failure.invalidRequest }
            var input = Components.Schemas.ThreadUpdateInput(requestId: requestID, threadId: id)
            switch update {
            case .pin(let pinned): input.pinned = pinned
            case .archive(let archived): input.archived = archived
            case .title(let title): input.title = try Self.checkedName(title, limit: 200)
            case .place(.section(let section, let before)):
                guard Self.hasReadIDs(section, before), id != before else { throw Failure.invalidRequest }
                input.placement = .case1(.init(beforeThreadId: before, kind: .section, sectionId: section))
            case .place(.pinned(let before)):
                guard Self.hasReadIDs(before), id != before else { throw Failure.invalidRequest }
                input.placement = .case2(.init(beforeThreadId: before, kind: .pinned))
            case .place(.ungrouped): input.placement = .case3(.init(kind: ._default))
            }
            return try prepare(requestID, Operations.ThreadUpdate.id, input) { client, input in
                guard try await client.threadUpdate(body: .json(input)).ok.body.json.ok
                else { throw Failure.invalidResponse }
            }
        }
    }

    private static func checkedName(_ value: String, limit: Int) throws -> String {
        let name = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name.unicodeScalars.count <= limit,
            name.rangeOfCharacter(from: .controlCharacters.union(.newlines)) == nil
        else { throw Failure.invalidRequest }
        return name
    }
}
