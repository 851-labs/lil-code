import AppKit
import LilCodeUI

/// Project, branch, location and host are chosen on the new thread screen.
final class ContextBar: Surface {
    let project = ComboBox("Project", placeholder: "Search projects…")
    let branch = ComboBox("Branch", placeholder: "Search branches…")
    let location = ComboBox("Location", placeholder: "Search locations…")
    let host = ComboBox("Host", placeholder: "Search hosts…", placement: .init(alignment: .trailing))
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
        add(project, branch, location, host)
    }
    required init?(coder: NSCoder) { nil }

    static func branchChoices(_ names: [String]) -> [ComboOption] {
        names.map { ComboOption($0, $0, symbol: "arrow.triangle.branch", section: "Branches") }
    }

    func refresh() {
        isHidden = model.selected != nil
        if isHidden {
            for box in [project, branch, location, host] { box.dismiss() }
            return
        }
        let draft = model.draft
        project.update(
            model.projects.map { ComboOption($0, $0, symbol: "folder", section: "Projects") },
            selected: model.project)
        branch.update(Self.branchChoices(model.branches), selected: draft.branch)
        location.update(
            Location.allCases.map { value in
                ComboOption(
                    value.rawValue, value.rawValue,
                    symbol: value == .local ? "internaldrive" : "square.stack.3d.up", section: "Location")
            }, selected: draft.location.rawValue)
        host.update(
            Host.allCases.map { value in
                ComboOption(value.rawValue, value.rawValue, symbol: value.symbol, section: "Hosts")
            }, selected: draft.identity.host.rawValue)
        for box in [project, branch, location, host] {
            box.toolTip = "Choose \(box.accessibilityLabel()?.lowercased() ?? "value") — \(box.title)"
        }
        if let live = model.connection?.state {
            project.isEnabled = false
            host.isEnabled = false
            location.isEnabled = live.coding && !live.locked
            branch.isEnabled = draft.location == .worktree && live.branches.count > 1 && !live.locked
            project.toolTip = model.project
            host.toolTip = Host.mac.rawValue
            branch.toolTip = live.coding ? "Base revision — \(draft.branch)" : "Isolated chat"
            location.toolTip = live.coding ? draft.location.rawValue : "No project files or commands"
        }
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        guard w > 0, h > 0 else { return }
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
