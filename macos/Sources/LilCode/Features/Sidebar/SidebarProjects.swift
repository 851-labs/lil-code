import AppKit
import LilCodeUI

/// Only saved folders are selectable. New Thread clears the folder selection.
final class SidebarProjects: Surface {
    private let heading = label("Projects", NSFont.smallSystemFontSize, .secondaryLabelColor, .semibold)
    let addProject = ActionButton("plus", "Add Project…")
    let list = NavigationList<String>("Projects")
    private let headerHeight: CGFloat = 36
    private var displayed: [ConnectedState.Project] = []
    private var pendingNames: [String] = []
    private var active: String?
    private(set) var listHeight: CGFloat = 0
    var focusEditor: () -> Void = {}

    init(model: ConversationModel) {
        super.init()
        addProject.controlSize = .small
        addProject.toolTip = nil
        addProject.setAccessibilityHelp("Choose a folder. File access is controlled in the composer.")
        addProject.invoke = { [weak model] in model?.perform(.addProject) }
        list.isHidden = true
        list.onSelect = { [weak self, weak model] id, source in
            guard let self, let model, let connection = model.connection else { return }
            model.perform(.chooseProject(id))
            // Keep the confirmed selection while a change is pending or denied.
            if connection.state.projectID != id {
                list.apply(list.items, selected: connection.state.projectID)
            }
            guard !connection.state.locked else { return }
            if source == .keyboard {
                window?.makeFirstResponder(list)
            } else {
                focusEditor()
            }
        }
        add(heading, addProject, list)
    }
    required init?(coder: NSCoder) { nil }

    func update(_ state: ConnectedState, animated: Bool) {
        addProject.isEnabled = !state.locked
        list.animationsEnabled = animated
        // Streaming and draft updates should preserve scrolling and focus.
        let pending = state.projects.isEmpty ? state.pendingProjectNames : []
        guard displayed != state.projects || active != state.projectID || pendingNames != pending else { return }
        let wasPending = !pendingNames.isEmpty
        displayed = state.projects
        pendingNames = pending
        active = state.projectID
        list.allowsKeyboardFocus = pendingNames.isEmpty

        let byName = Dictionary(grouping: state.projects, by: { $0.name.lowercased() })
        var items = state.projects.map { project in
            var item = NavigationItem(project.id, project.name, symbol: "folder", height: 31)
            if project.id == active {
                item.symbol = "folder.fill"
                item.symbolColor = .controlAccentColor
            }
            item.truncatesMiddle = true
            item.toolTip = project.path
            item.accessibilityLabel = "\(project.name), \(project.path)"
            let peers = byName[project.name.lowercased(), default: []]
            if peers.count > 1 {
                item.subtitle = Self.parent(of: project.path, among: peers.map(\.path))
                item.height = 43
            }
            return item
        }
        // A heading without disclosure is static text for both AppKit and
        // VoiceOver. A placeholder never carries a saved project's identifier.
        for (index, name) in pendingNames.enumerated() {
            var item = NavigationItem("pending-\(index)", name, role: .heading, height: 31)
            item.trailingSymbol = "lock"
            item.truncatesMiddle = true
            item.accessibilityLabel = "\(name), waiting for project verification"
            items.append(item)
        }
        list.isHidden = items.isEmpty
        listHeight = items.isEmpty ? 0 : items.reduce(10) { $0 + $1.height }
        list.apply(items, selected: active, reveal: active, animated: !wasPending && pendingNames.isEmpty)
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
        let limit = hasThreads ? floor(available * 0.4) : available - headerHeight
        return headerHeight + min(listHeight, max(104, limit))
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let size = addProject.fittingSize
        let center = headerHeight / 2
        addProject.place(w - size.width - 12, center - size.height / 2, size.width, size.height)
        heading.place(22, center - 8, addProject.frame.minX - 26, 16)
        let height = bounds.height - headerHeight
        let shrinking = list.frame.height > height
        list.place(0, headerHeight, w, height)
        if shrinking, let selected = list.selectedID { list.reveal(selected) }
    }
}
