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
    private var choices: ContextChoices?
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
        guard let choices else { return }
        model.chooseProjectItem(id, from: choices, preferences: preferences)
        focusEditor()
    }

    private func managementMenu() -> ComboBox.Submenu? {
        guard let choices, !choices.locked, let options = choices.project.management else { return nil }
        return ComboBox.Submenu(
            title: "Manage Projects",
            help: "Hiding a project only removes it from the picker. Its chats and permissions stay the same.",
            options: options
        ) { [weak self] id in
            guard let self else { return }
            if id == "add" {
                project.dismiss()
                chooseProject(id)
            } else {
                model.toggleProjectVisibility(id, from: choices, preferences: preferences)
                refresh()
            }
        }
    }

    private func renderProject(_ menu: ProjectMenu) {
        let options = menu.options
        let selection = menu.selection
        project.update(options, selected: selection)
        if let selected = options.first(where: { $0.id == selection }), !selected.detail.isEmpty {
            project.title = selected.detail + "/" + selected.title
        }
        project.toolTip = menu.path ?? "Choose a project"
        project.setAccessibilityValue(menu.path ?? project.title)
    }

    package func refresh() {
        let next = model.contextChoices(hiddenProjects: preferences.hiddenProjects)
        let previous = choices
        if isHidden != (next == nil) { isHidden = next == nil }
        guard previous != next else { return }
        choices = next
        if next?.key != previous?.key || next?.locked == true {
            for box in [project, branch, location, host] { box.dismiss() }
        }
        guard let next else { return }
        if previous?.host != next.host {
            host.update(next.hosts, selected: next.host.rawValue)
            host.toolTip = next.hostHelp
        }
        host.isEnabled = !next.locked
        if previous?.project != next.project { renderProject(next.project) }
        project.isEnabled = !next.locked
        location.isHidden = next.project.id == nil
        location.isEnabled = next.canChooseLocation
        if previous?.location != next.location {
            location.update(next.locations, selected: next.location.rawValue)
        }
        location.toolTip = next.locationHelp
        location.setAccessibilityHelp(next.locationHelp)
        branch.isHidden = !next.showsBranch
        branch.isEnabled = next.canChooseBranch
        if previous?.branches != next.branches || previous?.branch != next.branch {
            branch.update(Self.branchChoices(next.branches), selected: next.branch)
        }
        branch.toolTip = "Base revision — \(next.branch)"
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
