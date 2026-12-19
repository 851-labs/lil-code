import AppKit
import LilCodeUI

/// Project, branch and host are draft choices. Once sent, they are read-only.
final class ContextBar: Surface {
    let project = ComboBox("Project", placeholder: "Search projects…")
    let branch = ComboBox("Branch", placeholder: "Search branches…")
    let location = ComboBox("Location", placeholder: "Search locations…")
    let host = ComboBox("Host", placeholder: "Search hosts…", placement: .init(alignment: .trailing))
    private let fixedProject = ContextLabel("Project")
    private let fixedBranch = ContextLabel("Branch")
    private let fixedLocation = ContextLabel("Location")
    private let fixedHost = ContextLabel("Host")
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
        add(project, branch, location, host, fixedProject, fixedBranch, fixedLocation, fixedHost)
    }
    required init?(coder: NSCoder) { nil }

    static func branchChoices(_ names: [String]) -> [ComboOption] {
        names.map { ComboOption($0, $0, symbol: "arrow.triangle.branch", section: "Branches") }
    }

    func refresh() {
        let active = model.current
        let draft = model.draft
        for box in [project, branch, location, host] {
            box.isHidden = active != nil
            if box.isHidden { box.dismiss() }
        }
        for label in [fixedProject, fixedBranch, fixedLocation, fixedHost] { label.isHidden = active == nil }
        if let active {
            fixedProject.show(model.project, symbol: "folder")
            fixedBranch.show(draft.branch, symbol: "arrow.triangle.branch")
            fixedHost.show(draft.identity.host.rawValue, symbol: draft.identity.host.symbol)
            fixedLocation.show(
                active.locationLabel, symbol: draft.location == .local ? "internaldrive" : "square.stack.3d.up")
        } else {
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
        }
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        guard w > 0, h > 0 else { return }
        let fixed = model.selected != nil
        let fields: [NSView] =
            fixed ? [fixedProject, fixedBranch, fixedLocation, fixedHost] : [project, branch, location, host]
        if !fixed {
            let value = model.draft.location
            let title = w < 510 && value == .worktree ? "Worktree" : value.rawValue
            if location.title != title { location.title = title }
        }
        let gap: CGFloat = fixed ? (w < 480 ? 10 : 18) : (w < 500 ? 2 : 6)
        var widths = fields.map { ceil($0.fittingSize.width) }
        var overflow = widths.reduce(0, +) + gap * 3 - w
        // Truncate long branch names first, keeping all four buttons available.
        for index in [1, 0, 2, 3] where overflow > 0 {
            let reduction = min(overflow, max(0, widths[index] - (fixed ? 46 : 66)))
            widths[index] -= reduction
            overflow -= reduction
        }
        var x: CGFloat = 0
        for (i, field) in fields.enumerated() {
            let height = fixed ? ceil(field.fittingSize.height) : 26
            field.place(i == 3 ? w - widths[i] : x, (h - height) / 2, widths[i], height)
            x = field.frame.maxX + gap
        }
    }
}

/// Read-only metadata for the current thread.
private final class ContextLabel: NSStackView {
    private let icon = NSImageView()
    private let field = NSTextField(labelWithString: "")
    private let name: String

    init(_ name: String) {
        self.name = name
        super.init(frame: .zero)
        orientation = .horizontal
        alignment = .centerY
        spacing = 4
        icon.contentTintColor = .secondaryLabelColor
        icon.setAccessibilityElement(false)
        field.textColor = .secondaryLabelColor
        addArrangedSubview(icon)
        addArrangedSubview(field)
        // Hidden labels also participate in the stack's initial Auto Layout pass.
        setFrameSize(fittingSize)
    }
    required init?(coder: NSCoder) { nil }

    func show(_ value: String, symbol: String) {
        guard field.stringValue != value else { return }
        field.stringValue = value
        icon.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        toolTip = "\(name) — \(value)"
        field.setAccessibilityLabel(toolTip)
    }
}
