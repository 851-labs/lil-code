import Foundation
import LilCodeUI

/// Only a new conversation can change its host, project or checkout.
struct ContextChoices: Equatable {
    let key: DraftKey
    let project: ProjectMenu
    let locked: Bool
    let host: Host
    let canChooseLocation: Bool
    let location: Location
    let branch: String
    let branches: [String]

    var hosts: [ComboOption] {
        let hosts = project.isSample ? Host.allCases : [.mac]
        return hosts.map { ComboOption($0.rawValue, $0.rawValue, symbol: $0.symbol) }
    }
    var hostHelp: String { project.isSample ? "Choose a sample host" : "New threads run on this Mac." }
    var locations: [ComboOption] {
        Location.allCases.map { value in
            let name = value == .local && !project.isSample ? "Project folder" : value.rawValue
            return ComboOption(value.rawValue, name, symbol: value == .local ? "folder" : "square.stack.3d.up")
        }
    }
    var locationHelp: String {
        canChooseLocation ? "Choose a location" : "Choose project access to start a worktree"
    }
    var showsBranch: Bool { project.id != nil && location == .worktree }
    var canChooseBranch: Bool { showsBranch && canChooseLocation && branches.count > 1 }
}

struct ProjectMenu: Equatable {
    enum Catalog: Equatable {
        case workspace([ConnectedState.Project], hidden: Set<String>)
        case samples([String])
    }
    let catalog: Catalog
    let name: String
    let id: String?
    let path: String?

    var isSample: Bool {
        if case .samples = catalog { return true }
        return false
    }
    var selection: String { id.map { "folder:" + $0 } ?? "none" }
    private static var addFolder: ComboOption { ComboOption("add", "Add Project…", symbol: "folder.badge.plus") }

    var management: [ComboOption]? {
        guard case .workspace(let folders, let hidden) = catalog else { return nil }
        return folders.map { folder in
            let show = hidden.contains(folder.id)
            return ComboOption(
                "folder:" + folder.id, (show ? "Show " : "Hide ") + folder.name,
                symbol: show ? "eye" : "eye.slash", detail: folder.path,
                section: "Show or hide in the project picker")
        } + [Self.addFolder]
    }

    var options: [ComboOption] {
        var options = [ComboOption("none", "No Project", symbol: "minus.circle")]
        switch catalog {
        case .workspace(let projects, let hidden):
            var folders = projects
            // A registered scope can arrive before the next catalog snapshot.
            if let id, !folders.contains(where: { $0.id == id }) {
                folders.append(.init(id: id, name: name, path: path ?? name))
            }
            let groups = Dictionary(grouping: folders, by: { $0.name.lowercased() })
            for folder in folders where folder.id == id || !hidden.contains(folder.id) {
                let peers = groups[folder.name.lowercased(), default: []]
                let detail = peers.count > 1 ? Self.parent(of: folder.path, among: peers.map(\.path)) : ""
                options.append(
                    ComboOption(
                        "folder:" + folder.id, folder.name, symbol: "folder", detail: detail, keywords: folder.path
                    ))
            }
            options.append(Self.addFolder)
            options.append(ComboOption("manage", "Manage Projects…", symbol: "slider.horizontal.3"))
        case .samples(let names):
            for name in names { options.append(ComboOption("folder:" + name, name, symbol: "folder")) }
        }
        return options
    }

    // Show enough of the parent path to distinguish same-named folders.
    private static func parent(of path: String, among paths: [String]) -> String {
        let parent = (path as NSString).deletingLastPathComponent
        let others = paths.filter { $0 != path }.map { ($0 as NSString).deletingLastPathComponent }
        let components = parent.split(separator: "/")
        for depth in components.indices {
            let suffix = components.suffix(depth + 1).joined(separator: "/")
            if !others.contains(where: { $0.hasSuffix("/" + suffix) }) { return suffix }
        }
        return parent
    }
}

extension ConversationModel {
    func contextChoices(hiddenProjects: Set<String>) -> ContextChoices? {
        guard selected == nil, !browsing else { return nil }
        let value = draft
        let state = connection?.state
        let menu: ProjectMenu
        if let state {
            menu = .init(
                catalog: .workspace(state.projects, hidden: hiddenProjects), name: project,
                id: state.projectID, path: state.projectPath)
        } else {
            menu = .init(catalog: .samples(projects), name: project, id: hasProject ? project : nil, path: nil)
        }
        return ContextChoices(
            key: draftKey, project: menu, locked: state?.locked == true,
            host: state == nil ? value.identity.host : .mac,
            canChooseLocation: canChooseLocation, location: value.location,
            branch: value.branch, branches: branches)
    }

    func chooseProjectItem(_ id: String, from shown: ContextChoices, preferences: DisplayPreferences) {
        guard !shown.locked, shown == contextChoices(hiddenProjects: preferences.hiddenProjects) else { return }
        switch id {
        case "add" where !shown.project.isSample: perform(.addProject)
        case "none": perform(.chooseProject(nil))
        default:
            guard id.hasPrefix("folder:") else { return }
            let project = String(id.dropFirst("folder:".count))
            guard shown.project.isSample || !preferences.hiddenProjects.contains(project) else { return }
            perform(.chooseProject(project))
        }
    }

    func toggleProjectVisibility(_ id: String, from shown: ContextChoices, preferences: DisplayPreferences) {
        guard !shown.locked, shown == contextChoices(hiddenProjects: preferences.hiddenProjects),
            case .workspace(let projects, _) = shown.project.catalog,
            let project = projects.first(where: { "folder:" + $0.id == id })
        else { return }
        preferences.hiddenProjects.formSymmetricDifference([project.id])
    }
}
