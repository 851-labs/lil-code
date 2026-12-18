import AppKit
import LilCodeUI

extension ComponentStory {
    package static let combo = ComponentStory(
        "combo-box", "Combo box", "magnifyingglass",
        "Type to filter. Use ↑ and ↓ to move, Return to choose a result and Esc to close the menu.",
        variants: ["Pickers", "Branches", "Filtered", "No results"], keywords: ["button", "host"]
    ) { variant in
        let model = ConversationModel(client: MockClient())
        let root = ExampleGroup()
        if variant == 0 {
            // Use the two real project bar controls so this also exercises
            // popover positioning, dismissal and focus restoration.
            let bar = ContextBar(model: model)
            bar.refresh()
            let branch = bar.branch
            let host = bar.host
            root.add(branch, host)
            let sample = ComponentExample(root, widths: 380...760) { _, _ in 30 }
            sample.note = "Open the branch and host menus to compare how they fit their contents."
            root.arrange = { size in
                let hostWidth = ceil(host.fittingSize.width)
                let width = min(ceil(branch.fittingSize.width), size.width - hostWidth - 12)
                branch.place(0, 2, width, 26)
                host.place(width + 12, 2, hostWidth, 26)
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

        let choices = ContextBar.branchChoices(model.branches)
        let panel = ComboPanel(placeholder: "Search branches…")
        panel.update(choices, selected: "main")
        panel.query = ["", "", "fix", "no matches"][variant]
        let material = NSVisualEffectView()
        material.material = .popover
        material.blendingMode = .withinWindow
        material.wantsLayer = true
        material.layer?.cornerCurve = .continuous
        material.layer?.cornerRadius = 18
        material.layer?.masksToBounds = true
        material.addSubview(panel)
        root.addSubview(material)
        root.arrange = { size in
            material.frame = CGRect(origin: .zero, size: size)
            panel.frame = material.bounds
        }
        let size = panel.intrinsicContentSize
        let sample = ComponentExample(root, widths: size.width...size.width) { _, _ in size.height }
        sample.note =
            [
                "",
                "Move the highlight to another branch. The checkmark stays on the current branch until you choose a new one.",
                "Clear the search to bring back the full list. The field stays in place as the results change.",
                "Edit the query or press Esc to clear it. Return leaves the current choice alone.",
            ][variant]
        panel.onDismiss = { [weak panel] in panel?.query = "" }
        panel.onSelect = { [weak panel, weak sample] id in
            panel?.update(choices, selected: id)
            sample?.didChange(id)
        }
        return sample
    }
}
