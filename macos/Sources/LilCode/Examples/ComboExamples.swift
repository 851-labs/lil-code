import AppKit
import LilCodeUI

extension ComponentStory {
    package static let combo = ComponentStory(
        "combo-box", "Combo box", "magnifyingglass",
        "Search branches, use ↑ and ↓ to highlight a result, then press Return. Esc dismisses the picker.",
        variants: ["Button", "Branches", "Filtered", "No results"]
    ) { variant in
        let model = ConversationModel(client: MockClient())
        let options = ContextBar.branchChoices(model.branches)
        let root = ExampleGroup()
        let button = ComboBox("Branch", placeholder: "Search branches…")
        button.update(options, selected: "main")
        if variant == 0 {
            root.addSubview(button)
            root.arrange = { [weak button] size in
                guard let button else { return }
                let width = min(ceil(button.fittingSize.width), size.width - 16)
                button.place((size.width - width) / 2, (size.height - 26) / 2, width, 26)
            }
        } else {
            let panel = button.panel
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
            panel.onDismiss = { [weak panel] in panel?.query = "" }
        }
        let size = variant == 0 ? CGSize(width: 260, height: 60) : button.panel.intrinsicContentSize
        let sample = ComponentExample(root, widths: size.width...size.width) { _, _ in size.height }
        button.onSelect = { [weak button, weak sample] id in
            button?.update(options, selected: id)
            button?.superview?.needsLayout = true
            sample?.didChange(id)
        }
        sample.stop = { button.dismiss() }
        return sample
    }
}
