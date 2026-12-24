import AppKit
import LilCodeClient
import LilCodeUI

extension ComponentStory {
    static let combo = ComponentStory(
        "combobox", "Combobox", "magnifyingglass",
        "Type to filter. Use ↑ and ↓ to move, Return to choose a result and Esc to close the menu.",
        variants: ["Pickers", "Alignment", "Branches", "Filtered", "No results"],
        keywords: ["button", "host", "combo-box", "popper", "placement"]
    ) { variant in
        if variant == 1 { return alignmentExample() }
        let model = ConversationModel(client: MockClient())
        if variant == 0 || variant == 2 { model.perform(.location(.worktree)) }
        let root = ExampleGroup()
        let bar = ContextBar(model: model)
        bar.refresh()
        if variant == 0 {
            // Use the two real project bar controls so this also exercises
            // menu placement, dismissal and focus restoration.
            let branch = bar.branch
            let host = bar.host
            root.add(branch, host)
            let sample = ComponentExample(root, widths: 380...760, resettable: true) { _, _ in 30 }
            sample.note =
                "Host aligns to its leading edge and Branch to its trailing edge. Scroll the page with a menu open."
            root.arrange = { size in
                let hostWidth = ceil(host.fittingSize.width)
                let width = min(ceil(branch.fittingSize.width), size.width - hostWidth - 12)
                let x = (size.width - width - hostWidth - 12) / 2
                host.place(x, 2, hostWidth, 26)
                branch.place(x + hostWidth + 12, 2, width, 26)
            }
            model.changed = { [weak bar, weak root, weak sample] in
                bar?.refresh()
                root?.needsLayout = true
                sample?.didChange(branch.title + " · " + host.title)
            }
            sample.stop = {
                bar.branch.dismiss()
                bar.host.dismiss()
                model.changed = {}
            }
            return sample
        }

        let preview = variant - 2
        let control = [bar.branch, bar.project, bar.host][preview]
        let panel = control.panel
        panel.query = ["", "lil", "offline"][preview]
        root.addSubview(panel)
        root.arrange = { panel.frame = CGRect(origin: .zero, size: $0) }
        let size = panel.intrinsicContentSize
        let sample = ComponentExample(root, widths: size.width...size.width, resettable: true) { _, _ in
            size.height
        }
        sample.note =
            [
                "Move the highlight to another branch. The checkmark stays on the current branch until you choose a new one.",
                "Clear the search to bring back every project. The field stays in place as the results change.",
                "Search for a host or press Esc to clear the query. Return leaves the current choice alone.",
            ][preview]
        panel.onDismiss = { [weak panel] in panel?.query = "" }
        model.changed = { [weak bar, weak sample] in
            bar?.refresh()
            sample?.didChange(control.title)
        }
        sample.stop = {
            model.changed = {}
            bar.host.dismiss()
            bar.project.dismiss()
            bar.branch.dismiss()
        }
        return sample
    }

    private static func alignmentExample() -> ComponentExample {
        let root = ExampleGroup()
        let sample = ComponentExample(root, widths: 340...590, resettable: true) { _, _ in 30 }
        sample.note =
            "Open each menu to compare its position. If there’s too little room below, the menu opens above."
        let choices = ContextBar.branchChoices(["main", "feature/searchable-pickers", "release"])
        let alignments: [(String, Popper.Alignment)] = [
            ("Leading", .leading), ("Center", .center), ("Trailing", .trailing),
        ]
        let pickers = alignments.map { title, alignment in
            let box = ComboBox(title, placeholder: "Search branches…", placement: .init(alignment: alignment))
            box.update(choices, selected: "main")
            box.title = title
            box.onSelect = { [weak box, weak sample] id in
                box?.update(choices, selected: id)
                box?.title = title
                sample?.didChange(title + " · " + id)
            }
            root.addSubview(box)
            return box
        }
        root.arrange = { size in
            for (i, box) in pickers.enumerated() {
                let width = ceil(box.fittingSize.width)
                box.place((size.width - width) * CGFloat(i) / 2, 2, width, 26)
            }
        }
        sample.stop = { for box in pickers { box.dismiss() } }
        return sample
    }
}
