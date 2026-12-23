import AppKit
import LilCodeUI

extension ComponentStory {
    package static let toolbar = ComponentStory(
        "toolbar", "Toolbar Buttons", "circle.grid.2x2",
        "The sidebar toggle, thread actions and inspector use Liquid Glass on macOS 26 and later.",
        variants: ["Enabled", "Disabled", "History"], keywords: ["back", "forward", "hover", "glass"]
    ) { variant in
        if variant == 2 {
            let buttons = ToolbarHistoryButtons("Navigation", back: "Back", forward: "Forward")
            let sample = ComponentExample(
                buttons.glassView(), widths: ToolbarHistoryButtons.width...ToolbarHistoryButtons.width,
                resettable: true
            ) { _, _ in 36 }
            sample.note = "Move between three pages. At either end, only the available direction highlights."
            let pages = ["General", "Accounts", "Shortcuts"]
            var index = 1
            buttons.update(back: true, forward: true)
            buttons.navigate = { [weak buttons, weak sample] step in
                guard pages.indices.contains(index + step) else { return }
                index += step
                buttons?.update(back: index > 0, forward: index < pages.count - 1)
                sample?.didChange(pages[index])
            }
            return sample
        }
        let root = ExampleGroup()
        let sample = ComponentExample(root, widths: 190...470) { _, _ in ToolbarLayout.standardHeight }
        sample.note =
            variant == 0
            ? "Search opens the command palette. The pencil starts a thread without a project."
            : "Disabled actions keep their position and shortcut hints."
        let buttons = [
            ToolbarPanelButton("sidebar.left", Shortcut.sidebar.help("Toggle sidebar")),
            ToolbarPanelButton("sidebar.right", Shortcut.inspector.help("Toggle inspector")),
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
        let prefs = DisplayPreferences()
        let view = SettingsContent(model: model, preferences: prefs)
        view.addSubview(ExampleWindowLights())
        view.select(SettingsSection.allCases[variant])
        let example = ComponentExample(view, widths: 700...980, resettable: true) { _, height in
            max(484, min(612, height))
        }
        model.changed = { [weak view] in view?.refresh() }
        view.didChangePreferences = { [weak example] in example?.didChange("Example preferences changed") }
        return example
    }

    package static let panels = ComponentStory(
        "panels", "Window Panels", "rectangle.split.3x1",
        "Drag either divider to resize, double-click to reset, or toggle the panels while they slide.",
        variants: ["Sidebar", "Inspector", "No motion"]
    ) { variant in
        let prefs = DisplayPreferences()
        prefs.panelAnimations = variant != 2
        let model = ConversationModel(client: MockClient())
        model.perform(.select(model.threads[0].id))
        let view = Content(model: model, preferences: prefs)
        view.addSubview(ExampleWindowLights(), positioned: .below, relativeTo: view.palette)
        let settings = SettingsPresenter(model: model, preferences: prefs)
        view.openSettings = { [weak view] page in settings.open(page, from: view?.window) }
        view.onModelChange = { [weak settings] in settings?.content.refresh() }
        if variant == 1 { view.toggleChanges() }
        let sample = ComponentExample(view, widths: 760...1300, resettable: true) { _, height in max(540, height) }
        sample.stop = { [weak model, weak view, weak settings] in
            settings?.close()
            view?.motion.finish()
            model?.changed = {}
            model?.perform(.stop)
        }
        return sample
    }
}

/// Show the space the title bar reserves without giving Pixelbook a second
/// set of window actions, keyboard stops or VoiceOver controls.
final class ExampleWindowLights: Surface {
    private let toolbar: Bool

    init(toolbar: Bool = true) {
        self.toolbar = toolbar
        super.init()
        setAccessibilityElement(false)
        let types: [NSWindow.ButtonType] = [.closeButton, .miniaturizeButton, .zoomButton]
        for (i, type) in types.enumerated() {
            guard let button = NSWindow.standardWindowButton(type, for: [.titled, .fullSizeContentView]) else {
                continue
            }
            button.action = nil
            button.isEnabled = false
            button.refusesFirstResponder = true
            button.setAccessibilityElement(false)
            button.setFrameOrigin(CGPoint(x: CGFloat(i) * 23, y: 0))
            addSubview(button)
        }
    }

    required init?(coder: NSCoder) { nil }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        let center = toolbar ? ToolbarLayout(in: window).midY : 16
        place(center - 7, center - 7, 60, 14)
    }
}
