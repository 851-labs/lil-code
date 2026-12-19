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
        case "buttons": buttons(i)
        case "segmented-controls": segments(SegmentSection.supported[i])
        case "tooltips": tooltips(live)
        case "combobox": combo(i)
        case "popper": popper(above: i == 1)
        case "grouped-form": form(sectioned: i == 0)
        case "navigation-list": navigation
        case "menus": menu(story.variants[i], live)
        case "divider": divider
        default: nil
        }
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
                let history = HistoryButtons("Navigation", back: "Back", forward: "Forward")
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
            let sidebar = GlassButton("sidebar.left", "Toggle sidebar")
            let actions = ToolbarSegments("Thread actions", items: [
                ("magnifyingglass", "Open command palette"),
                ("square.and.pencil", "New thread"),
            ], width: 66)
            let group = actions.glassView()
            let inspector = GlassButton("sidebar.right", "Toggle inspector")
            for control in [sidebar, actions, inspector] {
                control.isEnabled = \(i == 0)
            }
            actions.onPress = { segment in
                print(segment == 0 ? "Open command palette" : "New thread")
            }
            """
    }

    private static func buttons(_ i: Int) -> String {
        let icons = i == 1
        let run = icons ? #""play.fill""# : #""", "Run""#
        let pin = icons ? #""pin""# : #""pin", "Pin""#
        return """
            let run = Tool(\(run), tip: "Run sample")
            let pin = Tool(\(pin), tip: "Pin example")
            let more = Tool("ellipsis", tip: "More options")
            for button in [run, pin, more] {
                button.controlSize = .large
                button.isEnabled = \(i != 2)
                if button.title.isEmpty {
                    if #available(macOS 26, *) { button.borderShape = .circle }
                    else { button.bezelStyle = .circular }
                }
            }
            var running = false
            run.invoke = { [weak run] in
                running.toggle()
                \(icons ? #"run?.icon = running ? "stop.fill" : "play.fill""# : #"run?.caption(running ? "Stop" : "Run")"#)
                run?.toolTip = running ? "Stop sample" : "Run sample"
            }
            more.invoke = { [weak more] in
                more?.choose(["Duplicate", "Rename", "Archive"], current: "") { print($0) }
            }
            """
    }

    private static func tooltips(_ live: NSView) -> String? {
        let tools = live.subviews.compactMap { $0 as? Tool }
        guard !tools.isEmpty else { return nil }
        let items = tools.map { tool in
            "    (\(String(reflecting: tool.icon)), \(String(reflecting: tool.toolTip ?? "")), \(String(reflecting: tool.accessibilityLabel() ?? ""))),"
        }.joined(separator: "\n")
        return """
            let items = [
            \(items)
            ]
            let buttons = items.map { icon, tip, label in
                let button = Tool(icon, tip: tip)
                button.controlSize = .large
                button.iconSize = 16
                if #available(macOS 26, *) { button.borderShape = .circle }
                else { button.bezelStyle = .circular }
                button.setAccessibilityLabel(label)
                return button
            }
            """
    }

    private static func menu(_ title: String, _ live: NSView) -> String? {
        guard let button = live.subviews.compactMap({ $0 as? NSPopUpButton }).first else { return nil }
        return """
            let menu = NSPopUpButton(frame: .zero, pullsDown: false)
            menu.addItems(withTitles: \(button.itemTitles))
            menu.setAccessibilityLabel(\(String(reflecting: title)))
            menu.selectItem(at: \(button.indexOfSelectedItem))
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
