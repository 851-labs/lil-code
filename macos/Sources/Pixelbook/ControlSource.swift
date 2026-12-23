import AppKit
import LilCodeClient
import LilCodeUI

/// Small, copyable usage examples of the public API. Keep the gallery's
/// measurement, mock store and "last action" feedback out of the snippets.
@MainActor
enum ControlSource {
    static func example(for story: ComponentStory, variant i: Int, live: NSView) -> String? {
        switch story.id {
        case "palette": palette(i)
        case "toolbar": toolbar(i)
        case "buttons": buttons(ButtonSection.supported[i])
        case "segmented-controls": segments(SegmentSection.supported[i])
        case "tooltips": tooltips(live)
        case "combobox": combo(i)
        case "popper": popper(above: i == 1)
        case "grouped-form": form(sectioned: i == 0)
        case "navigation-list": navigation
        case "menus": menu(story.variants[i], live)
        case "divider": divider
        case "surfaces": surfaces(behind: i == 0)
        default: nil
        }
    }

    private static func surfaces(behind: Bool) -> String {
        let mode = behind ? "behindWindow" : "withinWindow"
        return """
            let mode: NSVisualEffectView.BlendingMode = .\(mode)
            let materials: [(String, NSVisualEffectView.Material)] = [
                ("Sidebar", .sidebar), ("Window", .windowBackground), ("Popover", .popover),
            ]
            let row = NSStackView()
            row.orientation = .horizontal
            row.distribution = .fillEqually
            row.spacing = 0
            for (name, material) in materials {
                let surface = NSVisualEffectView()
                surface.material = material
                surface.blendingMode = mode
                let label = NSTextField(labelWithString: name)
                label.font = .systemFont(ofSize: 13, weight: .medium)
                label.translatesAutoresizingMaskIntoConstraints = false
                surface.addSubview(label)
                row.addArrangedSubview(surface)
                NSLayoutConstraint.activate([
                    surface.heightAnchor.constraint(equalToConstant: 132),
                    label.centerXAnchor.constraint(equalTo: surface.centerXAnchor),
                    label.centerYAnchor.constraint(equalTo: surface.centerYAnchor),
                ])
            }
            """
    }

    private static func palette(_ i: Int) -> String {
        let query = ["", "lil", "no-matches"][i]
        return """
            let palette = CommandPalette()
            let host = Surface()
            host.addSubview(palette)
            palette.frame = host.bounds
            palette.autoresizingMask = [.width, .height]
            let actions = [
                PaletteAction("New Thread", icon: "square.and.pencil") { print("New") },
                PaletteAction("lil-code", icon: "folder", hint: "Project") { print("Open") },
            ]
            palette.present(actions, query: "\(query)")
            """
    }

    private static func toolbar(_ i: Int) -> String {
        if i == 2 {
            return """
                let history = ToolbarHistoryButtons("Navigation", back: "Back", forward: "Forward")
                let view = history.glassView()
                let pages = ["General", "Accounts", "Shortcuts"]
                var index = 1
                history.update(back: true, forward: true)
                history.navigate = { [weak history] step in
                    guard pages.indices.contains(index + step) else { return }
                    index += step
                    history?.update(back: index > 0, forward: index < pages.count - 1)
                    print(pages[index])
                }
                """
        }
        return """
            let sidebar = ToolbarPanelButton("sidebar.left", "Toggle sidebar")
            let actions = ToolbarSegments("Thread actions", items: [
                ("magnifyingglass", "Open command palette"),
                ("square.and.pencil", "New thread"),
            ], width: 66)
            let group = actions.glassView()
            let inspector = ToolbarPanelButton("sidebar.right", "Toggle inspector")
            for control in [sidebar, actions, inspector] {
                control.isEnabled = \(i == 0)
            }
            actions.onPress = { segment in
                print(segment == 0 ? "Open command palette" : "New thread")
            }
            """
    }

    private static func tooltips(_ live: NSView) -> String? {
        let tools = live.subviews.compactMap { $0 as? ActionButton }
        guard !tools.isEmpty else { return nil }
        let items = tools.map { tool in
            "    (\(String(reflecting: tool.icon)), \(String(reflecting: tool.toolTip ?? "")), \(String(reflecting: tool.accessibilityLabel() ?? ""))),"
        }.joined(separator: "\n")
        return """
            let items = [
            \(items)
            ]
            let buttons = items.map { icon, tip, label in
                let button = ActionButton.circular(icon, tip: tip)
                button.iconSize = 16
                button.setAccessibilityLabel(label)
                return button
            }
            """
    }

    private static func menu(_ title: String, _ live: NSView) -> String? {
        guard let button = live.subviews.compactMap({ $0 as? NSPopUpButton }).first else { return nil }
        return """
            let menu = NSPopUpButton(frame: .zero, pullsDown: false)
            let titles = \(button.itemTitles)
            menu.addItems(withTitles: titles)
            menu.setAccessibilityLabel(\(String(reflecting: title)))
            menu.selectItem(at: \(button.indexOfSelectedItem))
            print(menu.titleOfSelectedItem ?? "")
            """
    }

    private static let divider = """
        let divider = PanelDivider(.leading)
        let left = MaterialPane()
        let root = Surface(.windowBackgroundColor)
        root.add(left, divider)
        var split: CGFloat = 254
        divider.reset = { [weak divider] in divider?.resize(254) }
        divider.resize = { [weak root, weak left, weak divider] value in
            guard let root else { return }
            split = min(root.bounds.width - 84, max(84, value.rounded()))
            left?.place(0, 0, split, root.bounds.height)
            divider?.place(split - 4, 0, 8, root.bounds.height)
        }
        """
}
