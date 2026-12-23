import AppKit
import LilCodeUI

/// These choices belong to the unsent draft. A conversation keeps the
/// account, device and checkout it was created with.
final class ContextBar: Surface {
    let host = ComboBox("Host", placeholder: "Search hosts…")
    let project = ComboBox("Project", placeholder: "Search projects…", maximumMenuWidth: 420)
    let location = ComboBox("Location", placeholder: "Search locations…", placement: .init(alignment: .trailing))
    let branch = ComboBox("Branch", placeholder: "Search branches…", placement: .init(alignment: .trailing))
    private let model: ConversationModel
    private let preferences: DisplayPreferences
    private var previousKey: Composer.DraftKey?
    private struct Choices: Equatable {
        let folders: [ConnectedState.Project]?
        let samples: [String]
        let project: String
        let id: String?
        let path: String?
        let hidden: Set<String>
        let locked: Bool
        let host: Host
        let canChooseLocation: Bool
        let location: Location
        let branch: String
        let branches: [String]
    }
    private var choices: Choices?
    private var widths: [CGFloat] = []
    private var manager: Popper?
    var focusEditor: () -> Void = {}

    init(model: ConversationModel, preferences: DisplayPreferences = DisplayPreferences()) {
        self.model = model
        self.preferences = preferences
        super.init()
        project.lineBreakMode = .byTruncatingMiddle
        project.onSelect = { [weak self] id in self?.chooseProject(id) }
        branch.onSelect = { [weak self] id in
            self?.model.perform(.branch(id))
            self?.focusEditor()
        }
        location.onSelect = { [weak self] value in
            guard let item = Location(rawValue: value) else { return }
            self?.model.perform(.location(item))
            self?.focusEditor()
        }
        host.onSelect = { [weak self] value in
            if let item = Host(rawValue: value) { self?.model.perform(.host(item)) }
            self?.focusEditor()
        }
        add(host, project, location, branch)
    }
    required init?(coder: NSCoder) { nil }

    static func branchChoices(_ names: [String]) -> [ComboOption] {
        names.map { ComboOption($0, $0, symbol: "arrow.triangle.branch", section: "Branches") }
    }

    private func chooseProject(_ id: String) {
        guard model.selected == nil, model.connection?.state.locked != true else { return }
        switch id {
        case "add": model.perform(.addProject)
        case "manage":
            manageProjects()
            return
        case "none": model.perform(.chooseProject(nil))
        default:
            guard id.hasPrefix("folder:") else { return }
            model.perform(.chooseProject(String(id.dropFirst("folder:".count))))
        }
        focusEditor()
    }

    private func manageProjects() {
        guard let live = model.connection?.state else { return }
        let panel = ComboPanel(placeholder: "Search projects…", maximumWidth: 460)
        panel.setAccessibilityLabel("Manage Projects")
        panel.setAccessibilityHelp(
            "Hiding a project only removes it from the picker. Its chats and permissions stay the same.")
        panel.update(managementOptions(live), selected: nil)
        let popper = Popper(content: panel) { [weak panel] available in
            guard let size = panel?.intrinsicContentSize else { return .zero }
            return CGSize(width: min(available.width, size.width), height: min(available.height, size.height))
        }
        panel.onDismiss = { [weak popper] in popper?.dismiss() }
        panel.onSelect = { [weak self] id in
            guard let self, let state = model.connection?.state, model.selected == nil, !state.locked else {
                return
            }
            if id == "add" {
                manager?.dismiss()
                chooseProject(id)
                return
            }
            guard let folder = state.projects.first(where: { "folder:" + $0.id == id }) else { return }
            if !preferences.hiddenProjects.insert(folder.id).inserted {
                preferences.hiddenProjects.remove(folder.id)
            }
            refresh()
        }
        popper.onDismiss = { [weak self] in
            self?.manager = nil
            self?.project.setAccessibilityExpanded(false)
            self?.project.setAccessibilityLinkedUIElements([])
        }
        guard popper.present(relativeTo: project) else { return }
        manager = popper
        project.setAccessibilityExpanded(true)
        project.setAccessibilityLinkedUIElements([panel])
        panel.focusSearch()
    }

    private func managementOptions(_ state: ConnectedState) -> [ComboOption] {
        var options = state.projects.map { folder in
            let hidden = preferences.hiddenProjects.contains(folder.id)
            return ComboOption(
                "folder:" + folder.id, (hidden ? "Show " : "Hide ") + folder.name,
                symbol: hidden ? "eye" : "eye.slash", detail: folder.path,
                section: "Show or hide in the project picker")
        }
        options.append(Self.addFolder)
        return options
    }

    private static let addFolder = ComboOption("add", "Add Project…", symbol: "folder.badge.plus")

    private func updateProject(_ live: ConnectedState?) {
        var options = [ComboOption("none", "No Project", symbol: "minus.circle")]
        var selection = "none"
        if let live {
            var folders = live.projects
            // A registered scope can arrive before the next catalog snapshot.
            if let id = live.projectID, !folders.contains(where: { $0.id == id }) {
                folders.append(.init(id: id, name: live.project, path: live.projectPath ?? live.project))
            }
            let groups = Dictionary(grouping: folders, by: { $0.name.lowercased() })
            for folder in folders
            where folder.id == live.projectID || !preferences.hiddenProjects.contains(folder.id) {
                let peers = groups[folder.name.lowercased(), default: []]
                let detail = peers.count > 1 ? Self.parent(of: folder.path, among: peers.map(\.path)) : ""
                options.append(
                    ComboOption(
                        "folder:" + folder.id, folder.name, symbol: "folder", detail: detail, keywords: folder.path
                    ))
            }
            if let id = live.projectID { selection = "folder:" + id }
            options.append(Self.addFolder)
            options.append(ComboOption("manage", "Manage Projects…", symbol: "slider.horizontal.3"))
            if let panel = manager?.content as? ComboPanel {
                panel.update(managementOptions(live), selected: nil)
                manager?.reposition()
            }
        } else {
            for name in model.projects {
                options.append(ComboOption("folder:" + name, name, symbol: "folder"))
            }
            if model.hasProject { selection = "folder:" + model.project }
        }
        project.update(options, selected: selection)
        if let selected = options.first(where: { $0.id == selection }), !selected.detail.isEmpty {
            project.title = selected.detail + "/" + selected.title
        }
        project.toolTip = live?.projectPath ?? "Choose a project"
        project.setAccessibilityValue(live?.projectPath ?? project.title)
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

    func refresh() {
        let live = model.connection?.state
        let key = Composer.DraftKey(model)
        let hidden = model.selected != nil || live?.browsing == true
        if hidden && isHidden { return }
        if isHidden != hidden { isHidden = hidden }
        if hidden || previousKey != key || live?.locked == true {
            for box in [project, branch, location, host] { box.dismiss() }
            manager?.dismiss()
        }
        previousKey = key
        guard !isHidden else { return }
        let draft = model.draft
        let next = Choices(
            folders: live?.projects, samples: live == nil ? model.projects : [], project: model.project,
            id: live?.projectID, path: live?.projectPath, hidden: preferences.hiddenProjects,
            locked: live?.locked == true,
            host: draft.identity.host, canChooseLocation: model.canChooseLocation, location: draft.location,
            branch: draft.branch, branches: model.branches)
        guard choices != next else { return }
        let previous = choices
        choices = next
        let hosts = live == nil ? Host.allCases : [.mac]
        if previous?.host != next.host {
            host.update(
                hosts.map { ComboOption($0.rawValue, $0.rawValue, symbol: $0.symbol) },
                selected: live == nil ? draft.identity.host.rawValue : Host.mac.rawValue)
        }
        host.toolTip = live == nil ? "Choose a sample host" : "New threads run on this Mac."
        host.isEnabled = live?.locked != true
        if previous?.folders != next.folders || previous?.samples != next.samples
            || previous?.hidden != next.hidden || previous?.project != next.project || previous?.id != next.id
            || previous?.path != next.path
        {
            updateProject(live)
        }
        project.isEnabled = !next.locked
        location.isHidden = !model.hasProject
        location.isEnabled = model.canChooseLocation
        if previous?.location != next.location {
            location.update(
                Location.allCases.map { value in
                    let name = value == .local && live != nil ? "Project folder" : value.rawValue
                    return ComboOption(
                        value.rawValue, name, symbol: value == .local ? "folder" : "square.stack.3d.up")
                }, selected: draft.location.rawValue)
        }
        location.toolTip = location.isEnabled ? "Choose a location" : "Choose project access to start a worktree"
        location.setAccessibilityHelp(location.toolTip)
        branch.isHidden = location.isHidden || draft.location != .worktree
        branch.isEnabled = !branch.isHidden && location.isEnabled && next.branches.count > 1
        if previous?.branches != next.branches || previous?.branch != next.branch {
            branch.update(Self.branchChoices(next.branches), selected: draft.branch)
        }
        branch.toolTip = "Base revision — \(draft.branch)"
        widths = [host, project, location, branch].map { ceil($0.fittingSize.width) }
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let fields = [host, project, location, branch].filter { !$0.isHidden }
        guard bounds.width > 0, bounds.height > 0 else { return }
        let gap: CGFloat = bounds.width < 500 ? 2 : 6
        let minimum = min(78, max(0, (bounds.width + gap) / CGFloat(fields.count) - gap))
        guard widths.count >= fields.count else { return }
        var widths = Array(self.widths.prefix(fields.count))
        var overflow = widths.reduce(0, +) + gap * CGFloat(fields.count - 1) - bounds.width
        for field in [project, branch, location, host] where overflow > 0 {
            guard let index = fields.firstIndex(of: field) else { continue }
            let reduction = min(overflow, max(0, widths[index] - minimum))
            widths[index] -= reduction
            overflow -= reduction
        }
        var x: CGFloat = 0
        for (index, field) in fields.enumerated() {
            if field === location {
                x = bounds.width - widths[index...].reduce(0, +) - (branch.isHidden ? 0 : gap)
            }
            field.place(x, bounds.midY - 13, widths[index], 26)
            x = field.frame.maxX + gap
        }
    }
}
