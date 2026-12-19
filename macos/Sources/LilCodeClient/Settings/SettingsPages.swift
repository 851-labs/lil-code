import AppKit
import LilCodeUI

final class SettingsGeneral: Surface {
    private let preferences: WindowPreferences
    private let model: ConversationModel
    let animationSwitch = NSSwitch()
    let timestamps = NSSwitch()
    private let context: GroupedForm.Section
    private let form: GroupedForm
    private let project = label("", 13, .secondaryLabelColor)
    private let host = label("", 13, .secondaryLabelColor)
    private let account = NSButton(title: "", target: nil, action: nil)
    var manage: () -> Void = {}

    init(model: ConversationModel, preferences: WindowPreferences) {
        self.preferences = preferences
        self.model = model
        let appearance = GroupedForm.Section(
            "Appearance",
            rows: [
                .init("Animate sidebar and inspector", trailing: animationSwitch),
                .init("Show thread timestamps", trailing: timestamps),
            ], footer: "Animations also follow the Reduce Motion setting in macOS.")
        context = GroupedForm.Section(
            "Current thread",
            rows: [
                .init("Project", trailing: project),
                .init("Host", trailing: host),
                .init("Account", trailing: account),
            ])
        form = GroupedForm([appearance, context])
        super.init()
        for (control, name) in [
            (animationSwitch, "Animate sidebar and inspector"), (timestamps, "Show thread timestamps"),
        ] {
            control.controlSize = .small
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
        addSubview(form)
        refresh()
    }
    required init?(coder: NSCoder) { nil }

    func refresh() {
        animationSwitch.state = preferences.panelAnimations ? .on : .off
        timestamps.state = preferences.showTimestamps ? .on : .off
        context.header = model.selected == nil ? "New thread" : "Current thread"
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

    func requiredHeight(width: CGFloat) -> CGFloat {
        40 + form.height(for: width - 40)
    }

    override func layout() {
        super.layout()
        form.place(20, 19, bounds.width - 40, requiredHeight(width: bounds.width) - 40)
        form.needsLayout = true
    }
}

/// Sidebar and app menus own these actions. This page only describes keyboard equivalents.
final class SettingsShortcuts: Surface {
    private let form: GroupedForm

    init() {
        form = GroupedForm(
            Shortcut.groups.map { name, items in
                .init(name, rows: items.map { .init($0.0, value: $0.1) })
            })
        super.init()
        addSubview(form)
    }
    required init?(coder: NSCoder) { nil }

    func requiredHeight(width: CGFloat) -> CGFloat {
        40 + form.height(for: width - 40)
    }

    override func layout() {
        super.layout()
        form.place(20, 19, bounds.width - 40, requiredHeight(width: bounds.width) - 40)
    }
}
