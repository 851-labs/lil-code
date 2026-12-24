import AppKit
import LilCodeUI

/// These choices belong to the unsent draft. A conversation keeps the
/// account, device and checkout it was created with.
package final class ContextBar: Surface {
    package let host = ComboBox("Host", placeholder: "Search hosts…", keepsMenuInWindow: true)
    package let project = ComboBox(
        "Project", placeholder: "Search projects…", maximumMenuWidth: 420, keepsMenuInWindow: true)
    let location = ComboBox(
        "Location", placeholder: "Search locations…", placement: .init(alignment: .trailing),
        keepsMenuInWindow: true)
    package let branch = ComboBox(
        "Branch", placeholder: "Search branches…", placement: .init(alignment: .trailing), keepsMenuInWindow: true)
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
    private var widths = [Composer.PickerWidth](repeating: .init(), count: 4)
    var focusEditor: () -> Void = {}

    package init(model: ConversationModel, preferences: DisplayPreferences = DisplayPreferences()) {
        self.model = model
        self.preferences = preferences
        super.init()
        project.lineBreakMode = .byTruncatingMiddle
        project.submenu = { [weak self] id in id == "manage" ? self?.managementMenu() : nil }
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

    package static func branchChoices(_ names: [String]) -> [ComboOption] {
        names.map { ComboOption($0, $0, symbol: "arrow.triangle.branch", section: "Branches") }
    }

    private func chooseProject(_ id: String) {
        guard model.selected == nil, model.connection?.state.locked != true else { return }
        switch id {
        case "add": model.perform(.addProject)
        case "none": model.perform(.chooseProject(nil))
        default:
            guard id.hasPrefix("folder:") else { return }
            model.perform(.chooseProject(String(id.dropFirst("folder:".count))))
        }
        focusEditor()
    }

    private func managementMenu() -> ComboBox.Submenu? {
        guard model.selected == nil, let live = model.connection?.state, !live.locked else { return nil }
        return ComboBox.Submenu(
            title: "Manage Projects",
            help: "Hiding a project only removes it from the picker. Its chats and permissions stay the same.",
            options: managementOptions(live)
        ) { [weak self] id in
            guard let self, let state = model.connection?.state, model.selected == nil, !state.locked else {
                return
            }
            if id == "add" {
                project.dismiss()
                chooseProject(id)
                return
            }
            guard let folder = state.projects.first(where: { "folder:" + $0.id == id }) else { return }
            if !preferences.hiddenProjects.insert(folder.id).inserted {
                preferences.hiddenProjects.remove(folder.id)
            }
            refresh()
        }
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

    package func refresh() {
        let live = model.connection?.state
        let key = Composer.DraftKey(model)
        let hidden = model.selected != nil || live?.browsing == true
        if hidden && isHidden { return }
        if isHidden != hidden { isHidden = hidden }
        if hidden || previousKey != key || live?.locked == true {
            for box in [project, branch, location, host] { box.dismiss() }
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
        needsLayout = true
    }

    private var segments: [CGRect] = []

    package override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        guard let last = segments.last else { return }
        let pixel = 1 / (window?.backingScaleFactor ?? 2)
        let rect = CGRect(x: 0, y: 0, width: min(last.maxX + 2, bounds.width), height: bounds.height)
            .insetBy(dx: pixel / 2, dy: pixel / 2)
        let capsule = NSBezierPath(roundedRect: rect, xRadius: rect.midY, yRadius: rect.midY)
        NSColor.systemFill.setFill()
        capsule.fill()
        NSColor.separatorColor.setStroke()
        capsule.lineWidth = pixel
        capsule.stroke()
        NSColor.separatorColor.setFill()
        for (left, right) in zip(segments, segments.dropFirst()) {
            let x = floor((left.maxX + right.minX) / 2)
            CGRect(x: x, y: floor(bounds.midY - 7), width: 1, height: 15).fill()
        }
    }

    package override func layout() {
        super.layout()
        let fields = [host, project, location, branch].filter { !$0.isHidden }
        guard bounds.width > 0, bounds.height > 0 else { return }
        // Keep the pickers together at their natural size. On narrow windows,
        // fit the whole group before truncating individual names.
        let gap: CGFloat = bounds.width < 500 ? 2 : 4
        let available = max(0, floor(bounds.width) - 4 - gap * CGFloat(fields.count - 1))
        let minimum = min(78, floor(available / CGFloat(fields.count)))
        var widths = fields.enumerated().map { self.widths[$0].measure($1) }
        var overflow = widths.reduce(0, +) - available
        for field in [project, branch, location, host] where overflow > 0 {
            guard let index = fields.firstIndex(of: field) else { continue }
            let reduction = min(overflow, max(0, widths[index] - minimum))
            widths[index] -= reduction
            overflow -= reduction
        }
        var x: CGFloat = 2
        for (index, field) in fields.enumerated() {
            field.place(x, bounds.midY - 13, widths[index], 26)
            x = field.frame.maxX + gap
        }
        let frames = fields.map(\.frame)
        if segments != frames {
            segments = frames
            needsDisplay = true
        }
    }
}
