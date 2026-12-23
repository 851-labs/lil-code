import AppKit
import LilCodeClient
import LilCodeUI

extension ComponentStory {
    static let groupedForm = ComponentStory(
        "grouped-form", "Grouped Form", "list.bullet.rectangle",
        "Combine switches, actions and values in the same sections used by Settings.",
        variants: ["Sections", "Read-only rows"], keywords: ["grouped list", "header", "footer", "switch", "form"]
    ) { variant in
        let form: GroupedForm
        if variant == 0 {
            let motion = NSSwitch()
            let timestamps = NSSwitch()
            for toggle in [motion, timestamps] { toggle.controlSize = .small }
            motion.state = .on
            form = GroupedForm([
                .init(
                    "Appearance",
                    rows: [
                        .init("Animate sidebar and inspector", trailing: motion),
                        .init("Show thread timestamps", trailing: timestamps),
                    ], footer: "Animations also follow the Reduce Motion setting in macOS."),
                .init(
                    "New thread",
                    rows: [
                        .init("Project", value: "Notes"),
                        .init("Host", value: "This Mac"),
                    ]),
            ])
        } else {
            form = GroupedForm([
                .init(
                    "Navigation",
                    rows: [
                        .init("Back", value: "⌘["),
                        .init("Forward", value: "⌘]"),
                        .init("Command Palette", value: "⌘K"),
                    ])
            ])
        }
        let sample = ComponentExample(form, widths: 260...510, resettable: variant == 0) { [weak form] width, _ in
            form?.height(for: width) ?? 0
        }
        sample.note =
            variant == 0
            ? "Change either switch. These preferences stay in this example."
            : "Pass a string for a trailing value, such as a keyboard shortcut."
        return sample
    }

    static let navigationList = ComponentStory(
        "navigation-list", "Navigation List", "list.bullet.indent",
        "Select a row or collapse the group. The arrow keys move between visible items.",
        variants: ["Disclosure and selection"], keywords: ["sidebar", "rows", "tree", "keyboard"]
    ) { _ in
        let list = NavigationList<String>("Folders")
        let sample = ComponentExample(list, widths: 240...340, resettable: true) { _, _ in 118 }
        var expanded = true
        var selected = "Notes"
        let render = { [weak list] in
            var folder = NavigationItem("projects", "Projects", symbol: "folder", role: .group)
            folder.expanded = expanded
            var rows = [folder]
            if expanded {
                for name in ["Notes", "Calendar"] {
                    var child = NavigationItem(name, name, symbol: "doc")
                    child.parent = folder.id
                    child.indentation = 18
                    rows.append(child)
                }
            }
            rows.append(.init("Archive", "Archive", symbol: "archivebox"))
            list?.apply(rows, selected: selected)
        }
        list.onSelect = { [weak sample] id, _ in
            selected = id
            render()
            sample?.didChange(id)
        }
        list.onDisclosure = { _ in
            expanded.toggle()
            render()
        }
        render()
        return sample
    }

    static let popper = ComponentStory(
        "popper", "Popper", "rectangle.on.rectangle",
        "Anchor a view to a control. Scroll or resize the window to see the panel follow its button.",
        variants: ["Below", "Above"], keywords: ["overlay", "position", "glass", "popup", "attachment"]
    ) { index in
        let trigger = ActionButton("tag", "Choose label")
        let panel = ComboPanel(placeholder: "Search labels…")
        let items = ["Design", "Documentation", "Testing"].map { ComboOption($0, $0, symbol: "tag") }
        panel.update(items, selected: nil)
        let position = Popper.Placement(side: index == 0 ? .below : .above, alignment: .center, gap: 6)
        let popper = Popper(content: panel, placement: position) { _ in panel.intrinsicContentSize }
        let sample = ComponentExample(trigger, widths: 144...144, resettable: true) { _, _ in 32 }
        sample.note =
            index == 0
            ? "The panel prefers the space below the button. Press Esc to dismiss it."
            : "The panel opens above when there’s room. Click outside to dismiss it."
        trigger.invoke = { [weak trigger] in
            guard let trigger else { return }
            if popper.isPresented {
                popper.dismiss()
            } else if popper.present(relativeTo: trigger) {
                panel.focusSearch()
            }
        }
        panel.onDismiss = { [weak popper] in popper?.dismiss() }
        panel.onSelect = { [weak trigger, weak panel, weak popper, weak sample] id in
            panel?.update(items, selected: id)
            trigger?.title = id
            sample?.didChange(id)
            popper?.dismiss()
        }
        popper.onDismiss = { [weak panel] in panel?.query = "" }
        sample.stop = { popper.dismiss() }
        return sample
    }
}
