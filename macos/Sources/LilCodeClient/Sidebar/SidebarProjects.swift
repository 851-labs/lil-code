import AppKit
import LilCodeUI

/// Project selection scopes the thread list. Keep Chats reachable above even
/// a long list of folders, and keep folder names out of the window's identity.
final class SidebarProjects: Surface {
    struct Choice: Hashable {
        let id: String?
        static let chats = Choice(id: nil)
    }

    let chats = NavigationList<Choice>("Conversations")
    private let heading = label("Projects", NSFont.smallSystemFontSize, .secondaryLabelColor, .semibold)
    let addProject = Tool("plus", "Add Project…")
    let list = NavigationList<Choice>("Projects")
    private let chatsHeight: CGFloat = 41
    private let headerHeight: CGFloat = 36
    private var displayed: [ConnectedState.Project] = []
    private var active: Choice?
    private(set) var listHeight: CGFloat = 0
    var focusEditor: () -> Void = {}

    init(model: ConversationModel) {
        super.init()
        addProject.controlSize = .small
        addProject.toolTip = nil
        addProject.setAccessibilityHelp("Choose a folder. File access is controlled in the composer.")
        addProject.invoke = { [weak model] in model?.perform(.addProject) }
        chats.hasVerticalScroller = false
        chats.verticalScrollElasticity = .none
        list.onSelect = { [weak self, weak model] choice, source in
            guard let self, let model, let connection = model.connection else { return }
            model.perform(.chooseProject(choice.id))
            // NavigationList highlights clicks immediately. Keep both lists
            // aligned with the composer while a change is pending or denied.
            if connection.state.projectID != choice.id {
                let selected = Choice(id: connection.state.projectID)
                chats.apply(chats.items, selected: selected == .chats ? .chats : nil)
                list.apply(list.items, selected: selected == .chats ? nil : selected)
            }
            guard !connection.state.locked else { return }
            if source == .keyboard {
                window?.makeFirstResponder(choice == .chats ? chats : list)
            } else {
                focusEditor()
            }
        }
        chats.onSelect = list.onSelect
        add(chats, heading, addProject, list)
    }
    required init?(coder: NSCoder) { nil }

    func update(_ state: ConnectedState, animated: Bool) {
        addProject.isEnabled = !state.locked
        chats.animationsEnabled = animated
        list.animationsEnabled = animated
        let selected = Choice(id: state.projectID)
        // Streaming and draft updates should preserve scrolling and focus.
        guard displayed != state.projects || active != selected else { return }
        displayed = state.projects
        active = selected
        var home = NavigationItem<Choice>(.chats, "Chats", symbol: "bubble.left.and.bubble.right.fill", height: 31)
        if selected == .chats { home.symbolColor = .controlAccentColor }
        chats.apply([home], selected: selected == .chats ? .chats : nil)

        let byName = Dictionary(grouping: state.projects, by: { $0.name.lowercased() })
        let items = state.projects.map { project in
            let choice = Choice(id: project.id)
            var item = NavigationItem(choice, project.name, symbol: "folder", height: 31)
            if choice == selected {
                item.symbol = "folder.fill"
                item.symbolColor = .controlAccentColor
            }
            item.truncatesMiddle = true
            item.toolTip = project.path
            item.accessibilityLabel = "\(project.name), \(project.path)"
            let peers = byName[project.name.lowercased(), default: []]
            if peers.count > 1 || project.name.lowercased() == "chats" {
                item.subtitle = Self.parent(of: project.path, among: peers.map(\.path))
                item.height = 43
            }
            return item
        }
        list.isHidden = items.isEmpty
        listHeight = items.isEmpty ? 0 : items.reduce(10) { $0 + $1.height }
        let folder = selected == .chats ? nil : selected
        list.apply(items, selected: folder, reveal: folder)
    }

    // Show enough of the parent path to tell identically named folders apart.
    private static func parent(of path: String, among paths: [String]) -> String {
        let parent = (path as NSString).deletingLastPathComponent
        let others = paths.filter { $0 != path }.map { ($0 as NSString).deletingLastPathComponent }
        let components = parent.split(separator: "/")
        for depth in components.indices {
            let suffix = components.suffix(depth + 1).joined(separator: "/")
            if !others.contains(where: { $0.hasSuffix("/" + suffix) }) { return suffix }
        }
        return parent
    }

    func height(available: CGFloat, hasThreads: Bool) -> CGFloat {
        let top = chatsHeight + headerHeight
        let limit = hasThreads ? floor(available * 0.4) : available - top
        return top + min(listHeight, max(104, limit))
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        chats.place(0, 0, w, chatsHeight)
        let size = addProject.fittingSize
        let center = chatsHeight + headerHeight / 2
        addProject.place(w - size.width - 12, center - size.height / 2, size.width, size.height)
        heading.place(22, center - 8, addProject.frame.minX - 26, 16)
        let top = chatsHeight + headerHeight
        let height = bounds.height - top
        let shrinking = list.frame.height > height
        list.place(0, top, w, height)
        if shrinking, let selected = list.selectedID { list.reveal(selected) }
    }
}
