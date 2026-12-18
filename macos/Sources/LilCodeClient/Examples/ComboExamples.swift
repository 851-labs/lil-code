import AppKit
import LilCodeUI

extension ComponentStory {
    package static let combo = ComponentStory(
        "combobox", "Combobox", "magnifyingglass",
        "Type to filter. Use ↑ and ↓ to move, Return to choose a result and Esc to close the menu.",
        variants: ["Pickers", "Branches", "Filtered", "No results"], keywords: ["button", "host", "combo-box"]
    ) { variant in
        let model = ConversationModel(client: MockClient())
        let root = ExampleGroup()
        let bar = ContextBar(model: model)
        bar.refresh()
        if variant == 0 {
            // Use the two real project bar controls so this also exercises
            // popover positioning, dismissal and focus restoration.
            let branch = bar.branch
            let host = bar.host
            root.add(branch, host)
            let sample = ComponentExample(root, widths: 380...760) { _, _ in 30 }
            sample.note = "Open the branch and host menus to compare how they fit their contents."
            root.arrange = { size in
                let hostWidth = ceil(host.fittingSize.width)
                let width = min(ceil(branch.fittingSize.width), size.width - hostWidth - 12)
                let x = (size.width - width - hostWidth - 12) / 2
                branch.place(x, 2, width, 26)
                host.place(x + width + 12, 2, hostWidth, 26)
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

        let control = [bar.branch, bar.project, bar.host][variant - 1]
        let panel = control.panel
        panel.query = ["", "lil", "offline"][variant - 1]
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
                "Clear the search to bring back every project. The field stays in place as the results change.",
                "Search for a host or press Esc to clear the query. Return leaves the current choice alone.",
            ][variant]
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
}
