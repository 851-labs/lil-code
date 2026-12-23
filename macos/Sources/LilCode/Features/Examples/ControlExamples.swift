import AppKit
import LilCodeUI

extension ComponentStory {
    package static let tooltips = ComponentStory(
        "tooltips", "Tooltips", "text.bubble",
        "Rest the pointer on a button to see its tooltip. Click the button to read it immediately.",
        variants: ["Actions", "Shortcuts", "Long text"]
    ) { variant in
        let root = ExampleGroup()
        let icons = ["square.and.pencil", "sidebar.left", "command", "sidebar.right"]
        let labels = ["New thread", "Toggle sidebar", "Command palette", "Toggle inspector"]
        let shortcuts: [Shortcut] = [.newThread, .sidebar, .palette, .inspector]
        let descriptions = [
            "Start a new conversation without a project",
            "Show or hide projects and pinned conversations",
            "Find a command or start a thread in another project",
            "Review proposed file changes alongside the current conversation",
        ]
        let result = ComponentExample(root, widths: 180...226) { _, _ in 36 }
        result.note =
            [
                "A short label names the action behind each icon.",
                "The shortcut comes from the same command as the menu item.",
                "A longer description explains what will change and where.",
            ][variant]
        let buttons = icons.enumerated().map { i, icon in
            let tip = [labels[i], shortcuts[i].help(labels[i]), descriptions[i]][variant]
            let button = ActionButton.circular(icon, tip: tip)
            button.setAccessibilityLabel(labels[i])
            button.iconSize = 16
            button.invoke = { [weak result, weak button] in result?.didChange(button?.toolTip ?? "") }
            root.addSubview(button)
            return button
        }
        root.arrange = { size in
            let x = (size.width - CGFloat(buttons.count) * 44 + 10) / 2
            for (i, b) in buttons.enumerated() {
                b.place(x + 44 * CGFloat(i), 1, 34, 34)
            }
        }
        return result
    }

    package static let menu = ComponentStory(
        "menus", "Menus", "chevron.up.chevron.down", "Choose a value to change the checkmark and button label.",
        variants: ["Access", "Host", "Project"]
    ) { variant in
        let choices = [Access.allCases.map(\.rawValue), Host.allCases.map(\.rawValue), MockClient().projects][
            variant]
        let root = ExampleGroup()
        let button = ExampleMenu(frame: .zero, pullsDown: false)
        button.addItems(withTitles: choices)
        button.setAccessibilityLabel(["Access", "Host", "Project"][variant])
        root.addSubview(button)
        let example = ComponentExample(root, resettable: true) { _, _ in 36 }
        root.arrange = { size in
            let fit = button.fittingSize
            button.place((size.width - fit.width) / 2, (size.height - fit.height) / 2, fit.width, fit.height)
        }
        button.example = example
        button.target = button
        button.action = #selector(ExampleMenu.reportChoice)
        return example
    }

    package static let splitter = ComponentStory(
        "divider", "Split Divider", "rectangle.split.2x1",
        "Drag the divider or double-click to restore the default width."
    ) { _ in
        let root = ExampleGroup(.windowBackgroundColor)
        let left = MaterialPane()
        let divider = PanelDivider(.leading)
        let a = label("", 12, .secondaryLabelColor)
        let b = label("", 12, .secondaryLabelColor)
        a.alignment = .center
        b.alignment = .center
        var split = Sidebar.defaultWidth
        left.content.addSubview(a)
        root.add(left, b, divider)
        let result = ComponentExample(root, widths: 360...820, resettable: true) { _, _ in 232 }
        root.arrange = { size in
            let w = min(split, size.width - 84)
            left.place(0, 0, w, size.height)
            divider.place(w - 4, 0, 8, size.height)
            a.place(0, size.height / 2 - 9, w, 18)
            b.place(w, size.height / 2 - 9, size.width - w, 18)
            a.stringValue = "\(Int(w)) pt"
            b.stringValue = "\(Int(size.width-w)) pt"
        }
        divider.reset = { [weak divider] in divider?.resize(Sidebar.defaultWidth) }
        divider.resize = { [weak root, weak result] value in
            guard let root else { return }
            split = min(root.bounds.width - 84, max(84, value.rounded()))
            root.needsLayout = true
            result?.didChange("Left pane \(Int(split)) pt")
        }
        return result
    }
}

private final class ExampleMenu: NSPopUpButton {
    weak var example: ComponentExample?
    @objc func reportChoice() { example?.didChange(titleOfSelectedItem ?? "") }
}
