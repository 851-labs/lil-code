import AppKit
import LilCodeUI

final class SettingsGeneral: Surface {
    private let preferences: WindowPreferences
    private let model: ConversationModel
    private let appearanceTitle = label("Appearance", 13, .labelColor, .semibold)
    private let appearanceBox = SettingsGroup(["Animate sidebar and inspector", "Show thread timestamps"])
    let animationSwitch = NSSwitch()
    let timestamps = NSSwitch()
    private let motionHelp = label(
        "Animations also follow the Reduce Motion setting in macOS.", 11.5, .secondaryLabelColor)
    private let context = label("Current thread", 13, .labelColor, .semibold)
    private let contextBox = SettingsGroup(["Project", "Host", "Account"])
    private let project = label("", 13, .secondaryLabelColor)
    private let host = label("", 13, .secondaryLabelColor)
    private let account = NSButton(title: "", target: nil, action: nil)
    private let simulationHelp = label(
        "This simulation uses sample projects and accounts. No files or credentials are changed.", 11.5,
        .secondaryLabelColor)
    var manage: () -> Void = {}

    init(model: ConversationModel, preferences: WindowPreferences) {
        self.preferences = preferences
        self.model = model
        super.init()
        for (control, name) in [
            (animationSwitch, "Animate sidebar and inspector"), (timestamps, "Show thread timestamps"),
        ] {
            control.setAccessibilityLabel(name)
            control.toolTip = name
            control.target = self
            control.action = #selector(update(_:))
        }
        project.alignment = .right
        host.alignment = .right
        account.image = NSImage(systemSymbolName: "chevron.forward", accessibilityDescription: nil)
        account.imagePosition = .imageTrailing
        account.toolTip = "Manage accounts"
        account.target = self
        account.action = #selector(manageAccounts)
        for help in [simulationHelp, motionHelp] {
            help.lineBreakMode = .byWordWrapping
            help.maximumNumberOfLines = 2
        }
        add(appearanceTitle, appearanceBox, motionHelp, context, contextBox, simulationHelp)
        appearanceBox.add(animationSwitch, timestamps)
        contextBox.add(project, host, account)
        refresh()
    }
    required init?(coder: NSCoder) { nil }

    func refresh() {
        animationSwitch.state = preferences.panelAnimations ? .on : .off
        timestamps.state = preferences.showTimestamps ? .on : .off
        context.stringValue = model.selected == nil ? "New thread" : "Current thread"
        project.stringValue = model.project
        host.stringValue = model.draft.identity.host.rawValue
        let name = model.account?.name ?? "Unavailable"
        account.title = "\(name) · \(model.draft.identity.provider)"
        account.setAccessibilityLabel("Manage \(name) in Accounts")
        needsLayout = true
    }
    @objc private func manageAccounts() { manage() }

    @objc private func update(_ sender: NSSwitch) {
        if sender === animationSwitch { preferences.panelAnimations = sender.state == .on }
        if sender === timestamps { preferences.showTimestamps = sender.state == .on }
    }

    override func layout() {
        super.layout()
        let w = bounds.width - 40
        appearanceTitle.place(28, 19, w - 20, 22)
        appearanceBox.place(20, 46, w, 76)
        for (i, control) in [animationSwitch, timestamps].enumerated() {
            let size = control.fittingSize
            control.place(w - 10 - size.width, CGFloat(i) * 38 + (38 - size.height) / 2, size.width, size.height)
        }
        motionHelp.place(28, 132, w - 20, 34)
        context.place(28, 183, w - 20, 22)
        contextBox.place(20, 210, w, 114)
        for (i, value) in [project, host].enumerated() {
            value.place(120, CGFloat(i) * 38 + 11, w - 128, 21)
        }
        let size = account.fittingSize
        account.place(w - size.width - 8, 95 - size.height / 2, size.width, size.height)
        simulationHelp.place(28, 334, w - 20, 36)
    }
}

/// Sidebar and app menus own these actions. This page only describes keyboard equivalents.
final class SettingsShortcuts: Surface {
    private let sections: [(NSTextField, SettingsGroup)]
    var requiredHeight: CGFloat {
        sections.reduce(16) { $0 + 55 + $1.1.groupHeight }
    }
    init() {
        let groups: [(String, [(String, String)])] = [
            (
                "Threads",
                [
                    ("New thread", "⌘N"),
                    ("Previous thread", "⌘["),
                    ("Next thread", "⌘]"),
                    ("Send message", "↩"),
                    ("Insert a new line", "⇧↩"),
                    ("Stop", "⌃⌘."),
                ]
            ),
            (
                "Window",
                [
                    ("Command palette", "⌘K"),
                    ("Toggle sidebar", "⌃⌘S"),
                    ("Toggle inspector", "⇧⌘D"),
                    ("Settings", "⌘.   or   ⌘,"),
                ]
            ),
            (
                "In Settings",
                [
                    ("General, Accounts, Shortcuts", "⌘1   ⌘2   ⌘3"),
                    ("Back and forward", "⌘[   ⌘]"),
                    ("Next section", "⌃Tab"),
                    ("Close Settings", "⌘W"),
                ]
            ),
        ]
        sections = groups.map { name, items in
            let group = SettingsGroup(items.map(\.0), values: items.map(\.1))
            return (label(name, 13, .labelColor, .semibold), group)
        }
        super.init()
        for (heading, group) in sections { add(heading, group) }
    }
    required init?(coder: NSCoder) { nil }
    override func layout() {
        super.layout()
        var y: CGFloat = 19
        for (heading, group) in sections {
            heading.place(28, y, bounds.width - 56, 22)
            group.place(20, y + 27, bounds.width - 40, group.groupHeight)
            y += group.groupHeight + 55
        }
    }
}

private final class SettingsGroup: NSBox {
    private let labels: [NSTextField]
    private let values: [NSTextField]
    private let separators: [NSBox]
    var groupHeight: CGFloat { CGFloat(labels.count) * 38 }

    init(_ text: [String], values: [String] = []) {
        labels = text.map { NSTextField(labelWithString: $0) }
        self.values = values.map { label($0, 13, .secondaryLabelColor) }
        separators = text.dropFirst().map { _ in
            let line = NSBox()
            line.boxType = .separator
            return line
        }
        super.init(frame: .zero)
        titlePosition = .noTitle
        contentViewMargins = .zero
        contentView = Surface()
        for name in labels { addSubview(name) }
        for value in self.values {
            value.alignment = .right
            addSubview(value)
        }
        for line in separators { addSubview(line) }
    }
    required init?(coder: NSCoder) { nil }
    override func layout() {
        super.layout()
        for (i, field) in labels.enumerated() {
            let y = CGFloat(i) * 38
            field.place(10, y + 10, bounds.width - 150, 20)
            if i > 0 { separators[i - 1].place(10, y, bounds.width - 20, 1) }
            if i < values.count { values[i].place(bounds.width - 150, y + 10, 139, 20) }
        }
    }
}
