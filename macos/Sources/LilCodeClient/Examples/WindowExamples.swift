import AppKit
import LilCodeUI

extension ComponentStory {
    package static let toolbar = ComponentStory(
        "toolbar", "Toolbar buttons", "circle.grid.2x2",
        "The sidebar toggle, thread actions and inspector use Liquid Glass on macOS 26 and later.",
        variants: ["Enabled", "Disabled"]
    ) { variant in
        let root = ExampleGroup()
        let sample = ComponentExample(root, widths: 190...470) { _, _ in ToolbarLayout.standardHeight }
        sample.note =
            variant == 0
            ? "Search opens the command palette. The pencil starts a thread in the current project."
            : "Disabled actions keep their position and shortcut hints."
        let buttons = [
            GlassButton("sidebar.left", Shortcut.sidebar.help("Toggle sidebar")),
            GlassButton("sidebar.right", Shortcut.inspector.help("Toggle inspector")),
        ]
        let actions = SidebarActions()
        actions.isEnabled = variant == 0
        actions.search = { [weak sample] in sample?.didChange("Open command palette") }
        actions.compose = { [weak sample] in sample?.didChange("New thread") }
        let actionView = actions.glassView()
        root.addSubview(actionView)
        for button in buttons {
            button.isEnabled = variant == 0
            button.invoke = { [weak sample, weak button] in sample?.didChange(button?.toolTip ?? "") }
            root.addSubview(button)
        }
        root.arrange = { size in
            let bar = ToolbarLayout(in: actions.window)
            bar.position(
                actionView, x: min(Sidebar.defaultWidth, size.width - 48) - 8 - SidebarActions.width,
                width: SidebarActions.width)
            for (i, button) in buttons.enumerated() {
                bar.position(button, x: i == 0 ? 12 : size.width - 48)
            }
        }
        return sample
    }

    package static let settings = ComponentStory(
        "settings", "Settings", "gearshape",
        "Select a section or try the switches. Preferences stay local to this example.",
        variants: SettingsSection.allCases.map(\.rawValue)
    ) { variant in
        let model = ConversationModel(client: MockClient())
        let prefs = WindowPreferences()
        let view = SettingsContent(model: model, preferences: prefs, embedded: true)
        view.select(SettingsSection.allCases[variant])
        let example = ComponentExample(view, widths: 700...980) { _, height in max(484, min(612, height)) }
        model.changed = { [weak view] in view?.refresh() }
        prefs.onChange = { [weak example] in example?.didChange("Example preferences changed") }
        return example
    }

    package static let panels = ComponentStory(
        "panels", "Window panels", "rectangle.split.3x1",
        "Drag either divider to resize, double-click to reset, or toggle the panels while they slide.",
        variants: ["Sidebar", "Inspector", "No motion"]
    ) { variant in
        let prefs = WindowPreferences()
        prefs.panelAnimations = variant != 2
        let model = ConversationModel(client: MockClient())
        model.perform(.select(model.threads[0].id))
        let view = Content(model: model, preferences: prefs)
        let settings = SettingsPresenter(model: model, preferences: prefs)
        view.openSettings = { [weak view] page in settings.open(page, from: view?.window) }
        view.onModelChange = { [weak settings] in settings?.content.refresh() }
        if variant == 1 { view.toggleChanges() }
        let sample = ComponentExample(view, widths: 760...1300) { _, height in max(540, height) }
        sample.stop = { [weak model, weak view, weak settings] in
            settings?.close()
            view?.motion.finish()
            model?.changed = {}
            model?.perform(.stop)
        }
        return sample
    }
}
