import AppKit
import LilCodeUI

extension ConnectedState {
    var composerProjectName: String {
        if let projectPath, projects.contains(where: { $0.id != projectID && $0.name == project }) {
            return projectPath
        }
        return project
    }
}

/// Live projects are chosen in the sidebar. Only offer a worktree and its
/// base on a new conversation that has explicit access to that project.
final class ContextBar: Surface {
    let project = ComboBox("Project", placeholder: "Search projects…")
    let branch = ComboBox("Branch", placeholder: "Search branches…")
    let location = ComboBox("Location", placeholder: "Search locations…")
    let host = ComboBox("Host", placeholder: "Search hosts…", placement: .init(alignment: .trailing))
    let projectName = label("", 13, .secondaryLabelColor, .medium)
    private let folder = NSImageView()
    private var previousKey: Composer.DraftKey?
    private let model: ConversationModel

    init(model: ConversationModel) {
        self.model = model
        super.init()
        project.onSelect = { [weak model] in
            guard let model, model.selected == nil else { return }
            model.perform(.new($0))
        }
        branch.onSelect = { [weak model] in model?.perform(.branch($0)) }
        location.onSelect = { [weak model] value in
            if let item = Location(rawValue: value) { model?.perform(.location(item)) }
        }
        host.onSelect = { [weak model] value in
            if let item = Host(rawValue: value) { model?.perform(.host(item)) }
        }
        folder.image = symbolImage(named: "folder")
        folder.contentTintColor = .secondaryLabelColor
        folder.setAccessibilityElement(false)
        projectName.lineBreakMode = .byTruncatingMiddle
        add(project, folder, projectName, branch, location, host)
    }
    required init?(coder: NSCoder) { nil }

    static func branchChoices(_ names: [String]) -> [ComboOption] {
        names.map { ComboOption($0, $0, symbol: "arrow.triangle.branch", section: "Branches") }
    }

    func refresh() {
        let live = model.connection?.state
        let key = Composer.DraftKey(model)
        isHidden = model.selected != nil || (live != nil && live?.projectID == nil)
        if isHidden || previousKey != key {
            for box in [project, branch, location, host] { box.dismiss() }
        }
        previousKey = key
        guard !isHidden else { return }
        let draft = model.draft
        project.isHidden = live != nil
        host.isHidden = live != nil
        folder.isHidden = live == nil
        projectName.isHidden = live == nil
        branch.update(Self.branchChoices(model.branches), selected: draft.branch)
        location.update(
            Location.allCases.map { value in
                let title = live != nil && value == .local ? "Project folder" : value.rawValue
                return ComboOption(
                    value.rawValue, title,
                    symbol: value == .local ? "internaldrive" : "square.stack.3d.up", section: "Location")
            }, selected: draft.location.rawValue)
        if let live {
            let path = live.projectPath ?? live.project
            projectName.stringValue = live.composerProjectName
            projectName.toolTip = path
            projectName.setAccessibilityLabel("Project, \(live.composerProjectName)")
            projectName.setAccessibilityHelp(path)
            project.isEnabled = false
            host.isEnabled = false
            location.isHidden = draft.access == .none
            location.isEnabled = !location.isHidden && live.canChooseAccess
            location.toolTip = "Choose where to work in \(path)"
            branch.isHidden = location.isHidden || draft.location != .worktree
            branch.isEnabled = !branch.isHidden && location.isEnabled && live.branches.count > 1
            branch.toolTip = "Base revision — \(draft.branch)"
        } else {
            project.update(
                model.projects.map { ComboOption($0, $0, symbol: "folder", section: "Projects") },
                selected: model.project)
            host.update(
                Host.allCases.map { value in
                    ComboOption(value.rawValue, value.rawValue, symbol: value.symbol, section: "Hosts")
                }, selected: draft.identity.host.rawValue)
            for box in [project, branch, location, host] {
                box.toolTip = "Choose \(box.accessibilityLabel()?.lowercased() ?? "value") — \(box.title)"
            }
        }
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        guard w > 0, h > 0 else { return }
        if model.connection != nil {
            let center = h / 2
            folder.place(8, center - 8, 16, 16)
            var end = w
            for box in [location, branch] where !box.isHidden {
                let width = min(ceil(box.fittingSize.width), max(0, end - 120))
                box.place(end - width, center - 13, width, 26)
                end = box.frame.minX - 6
            }
            projectName.place(30, center - 9, end - 30, 18)
            return
        }
        let fields = [project, branch, location, host]
        let value = model.draft.location
        let title = w < 510 && value == .worktree ? "Worktree" : value.rawValue
        if location.title != title { location.title = title }
        let gap: CGFloat = w < 500 ? 2 : 6
        var widths = fields.map { ceil($0.fittingSize.width) }
        var overflow = widths.reduce(0, +) + gap * 3 - w
        // Truncate long branch names first, keeping all four buttons available.
        for index in [1, 0, 2, 3] where overflow > 0 {
            let reduction = min(overflow, max(0, widths[index] - 66))
            widths[index] -= reduction
            overflow -= reduction
        }
        var x: CGFloat = 0
        for (i, field) in fields.enumerated() {
            let height: CGFloat = 26
            field.place(i == 3 ? w - widths[i] : x, (h - height) / 2, widths[i], height)
            x = field.frame.maxX + gap
        }
    }
}
