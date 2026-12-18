import AppKit

extension ComponentStory {
    package static let sidebar = ComponentStory(
        "sidebar", "Sidebar", "sidebar.left", "Collapse projects and move between conversations.",
        variants: ["New thread", "Selected", "Needs input"]
    ) { variant in
        let model = ConversationModel(client: MockClient())
        if variant != 0 {
            let selection =
                variant == 1
                ? model.threads[0]
                : model.threads.first {
                    if case .waiting = $0.phase { return true }
                    return false
                }
            if let selection { model.perform(.select(selection.id)) }
        }
        let sidebar = Sidebar(model: model)
        let root = PanelExample(sidebar, toggle: sidebar.toggle, leading: true)
        let palette = CommandPalette()
        root.addSubview(palette)
        palette.frame = root.bounds
        palette.autoresizingMask = [.width, .height]
        let result = ComponentExample(root, widths: 235...390) { _, height in max(390, height) }
        sidebar.commands.invoke = { [weak palette, weak model] in
            guard let model else { return }
            palette?.present(
                model.projects.map { project in
                    PaletteAction("New thread in " + project, icon: "folder") { [weak model] in
                        model?.perform(.new(project))
                    }
                })
        }
        model.changed = { [weak model, weak result, weak sidebar] in
            guard let model else { return }
            sidebar?.update()
            result?.didChange(
                model.current?.title ?? "New in \(model.project)")
        }
        sidebar.update()
        return result
    }

    package static let palette = ComponentStory(
        "palette", "Command palette", "command",
        "Type to filter. Use ↑ and ↓ to choose, Return to run, or Esc to dismiss.",
        variants: ["All commands", "Filtered", "No results"]
    ) { variant in
        let root = ExampleGroup()
        let open = Tool("command", "Open command palette", tip: "Open command palette  ⌘K")
        let palette = CommandPalette()
        root.add(open, palette)
        root.arrange = { size in
            open.place((size.width - 194) / 2, (size.height - 36) / 2, 194, 36)
            palette.frame = CGRect(origin: .zero, size: size)
        }
        let example = ComponentExample(root, widths: 365...820) { _, height in max(330, min(530, height)) }
        let model = ConversationModel(client: MockClient())
        let scene = Content(model: model)
        let reveal = { [weak example, weak palette, scene] in
            guard let palette else { return }
            let actions = scene.paletteActions().map { item in
                PaletteAction(item.title, icon: item.icon, hint: item.hint, keywords: item.keywords) {
                    [weak example] in
                    item.run()
                    example?.didChange(item.title)
                }
            }
            palette.present(actions, query: ["", "lil", "no-matches"][variant])
        }
        open.invoke = reveal
        example.activate = reveal
        return example
    }
}

extension ComponentStory {
    package static let changes = ComponentStory(
        "changes", "Changes inspector", "sidebar.right",
        "Pick a file to inspect its patch. The files are sample data.",
        variants: ["Mixed edits", "Approved", "Empty"]
    ) { variant in
        var item = MockClient().history[0]
        if variant == 1 { item.changes = [MockClient.approvedPatch(MockClient.review), MockClient.existing] }
        if variant == 2 { item.changes = [] }
        let view = ChangesView()
        let root = PanelExample(view, toggle: view.close, leading: false)
        view.show(item)
        return ComponentExample(root, widths: 312...520) { _, height in max(height, 405) }
    }
}

/// Keep the production panel button accessible when previewing either side in isolation.
private final class PanelExample: Surface {
    private let pane: MaterialPane
    private let toggle: GlassButton
    private let leading: Bool
    private let motion = PanelMotion()
    private var open = true
    private var destination: CGPoint { CGPoint(x: open ? bounds.width : 0, y: 0) }

    init(_ pane: MaterialPane, toggle: GlassButton, leading: Bool) {
        self.pane = pane
        self.toggle = toggle
        self.leading = leading
        super.init()
        add(pane, toggle)
        motion.changed = { [weak self] in self?.needsLayout = true }
        toggle.invoke = { [weak self] in
            guard let self else { return }
            open.toggle()
            motion.move(to: destination, in: self, animated: true)
        }
    }
    required init?(coder: NSCoder) { nil }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil { motion.finish() }
        super.viewWillMove(toWindow: newWindow)
    }

    override func layout() {
        super.layout()
        if motion.target != destination { motion.move(to: destination, in: self, animated: false) }
        let offset = bounds.width - motion.value.x.rounded()
        pane.isHidden = motion.value.x == 0
        pane.place(leading ? -offset : offset, 0, bounds.width, bounds.height)
        let inset = min(bounds.width - 44, offset + 8)
        toggle.place(leading ? bounds.width - inset - 36 : inset, 8, 36, 36)
    }
}
