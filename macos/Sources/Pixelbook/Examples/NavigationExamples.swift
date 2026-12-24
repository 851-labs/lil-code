import AppKit
import LilCodeClient
import LilCodeFixtures
import LilCodeUI

private enum SidebarSample: String, CaseIterable {
    case empty = "Empty"
    case shared = "Shared history"
    case projects = "By project"
    case draft = "New Thread"
    case approval = "Needs approval"
}

extension ComponentStory {
    static let sidebar = ComponentStory(
        "sidebar", "Sidebar", "sidebar.left",
        "Open conversations across accounts and projects. Right-click the background to change grouping or create a section.",
        variants: SidebarSample.allCases.map(\.rawValue),
        keywords: ["new thread", "grouping", "host", "pin", "archive", "folders", "no project"]
    ) { index in
        let sample = SidebarSample.allCases[index]
        switch sample {
        case .empty, .shared, .projects:
            let workspace = ExampleWorkspace(
                project: sample == .projects ? ExampleWorkspace.fieldbook : nil,
                firstRun: sample == .empty, sampleHistory: sample != .empty,
                secondProject: sample == .projects ? ExampleWorkspace.folders[1] : nil)
            let sidebar = Sidebar(model: workspace.model)
            if sample == .projects { sidebar.groupBy(.project) }
            let example = sidebarExample(sidebar)
            if sample == .empty { example.note = "New Thread stays at the top, even before the first message." }
            if sample == .projects { example.note = "The two Fieldbook folders have different parent folders." }
            workspace.attach(to: example)
            return example
        case .draft, .approval:
            let model = ConversationModel(client: MockClient())
            if sample == .approval,
                let request = model.threads.first(where: {
                    if case .waiting = $0.phase { return true }
                    return $0.needsReview
                })
            {
                model.perform(.select(request.id))
            } else {
                model.perform(.newThread)
            }
            return sidebarExample(Sidebar(model: model))
        }
    }

    static let sections = ComponentStory(
        "sections", "Sections", "folder.badge.plus",
        "Drag a thread to a section or use Move to Section in its menu. Pin, archive and restore from the same menu.",
        variants: ["Custom", "Archived", "By host"]
    ) { variant in
        let model = ConversationModel(client: MockClient())
        let sidebar = Sidebar(model: model)
        switch variant {
        case 0:
            let projects = ThreadSection(id: UUID(), name: "Side Projects")
            let icebox = ThreadSection(id: UUID(), name: "Icebox")
            sidebar.organize(.create(projects, moving: model.threads[3].id))
            sidebar.organize(.create(icebox, moving: model.threads[6].id))
            model.perform(.select(model.threads[3].id))
        case 1:
            sidebar.toggleGroup(.main)
            sidebar.toggleGroup(.archived)
            if let archived = model.threads.first(where: { $0.archived }) {
                model.perform(.select(archived.id))
            }
        default:
            sidebar.groupBy(.host)
            sidebar.toggleGroup(.host(Host.mac.rawValue))
            model.perform(.select(model.threads[6].id))
        }
        return sidebarExample(sidebar)
    }

    private static func sidebarExample(_ sidebar: Sidebar) -> ComponentExample {
        let model = sidebar.model
        let root = PanelExample(sidebar, toggle: sidebar.toggle, leading: true)
        let result = ComponentExample(root, widths: 220...390, resettable: true) { _, height in max(390, height) }
        model.changed = { [weak model, weak result, weak sidebar] in
            guard let model else { return }
            sidebar?.update()
            result?.didChange(model.current?.title ?? model.connection?.state.projectPath ?? model.project)
        }
        sidebar.update()
        return result
    }

    static let palette = ComponentStory(
        "palette", "Command Palette", "command",
        "Search the sample commands below. Use ↑ and ↓ to choose, Return to run, or Esc to dismiss. Press ⌘K to find a Pixelbook page.",
        variants: ["All commands", "Filtered", "No results"]
    ) { variant in
        let root = ExampleGroup()
        let open = ActionButton("command", "Open command palette", tip: "Open this example")
        let palette = CommandPalette()
        root.add(open, palette)
        root.arrange = { size in
            open.place((size.width - 194) / 2, (size.height - 36) / 2, 194, 36)
            palette.frame = CGRect(origin: .zero, size: size)
        }
        let example = ComponentExample(root, widths: 365...820, resettable: true) { _, _ in 330 }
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
        // Prepare the embedded list while it has no window. Only opening
        // the palette explicitly should take focus from another section.
        reveal()
        example.activate = reveal
        return example
    }
}

extension ComponentStory {
    static let changes = ComponentStory(
        "changes", "Changes Inspector", "sidebar.right",
        "Pick a file to inspect its patch. The files are sample data.",
        variants: ["Mixed edits", "Approved", "Empty"]
    ) { variant in
        var item = MockClient().history[0]
        if variant == 1 { item.changes = [MockClient.approvedPatch(MockClient.review), MockClient.existing] }
        if variant == 2 { item.changes = [] }
        let view = ChangesView()
        let root = PanelExample(view, toggle: view.close, leading: false)
        view.show(item)
        return ComponentExample(root, widths: 312...520, resettable: true) { _, height in max(height, 405) }
    }
}

/// Keep the production panel button accessible when previewing either side in isolation.
private final class PanelExample: Surface {
    private let pane: MaterialPane
    private let toggle: ToolbarPanelButton
    private let leading: Bool
    private let motion = PanelMotion()
    private var open = true
    private var destination: CGPoint { CGPoint(x: open ? bounds.width : 0, y: 0) }

    init(_ pane: MaterialPane, toggle: ToolbarPanelButton, leading: Bool) {
        self.pane = pane
        self.toggle = toggle
        self.leading = leading
        super.init()
        clipsToBounds = true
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
        (pane as? ChangesView)?.positionHeader(visibleWidth: bounds.width - offset)
        ToolbarLayout(in: window).position(toggle, x: leading ? 12 : bounds.width - 48)
    }
}
