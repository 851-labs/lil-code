import AppKit
import LilCodeUI

extension ComponentStory {
    package static let surfaces = ComponentStory(
        "surfaces", "Surfaces", "square.on.square", "Compare AppKit materials in the current appearance.",
        variants: ["Behind window", "Within window"]
    ) { index in
        let root = ExampleGroup()
        let materials: [(String, NSVisualEffectView.Material)] = [
            ("Sidebar", .sidebar), ("Window", .windowBackground), ("Popover", .popover),
        ]
        let layers = materials.map { name, material in
            let surface = NSVisualEffectView()
            surface.material = material
            surface.blendingMode = index == 0 ? .behindWindow : .withinWindow
            let text = label(name, 13, .labelColor, .medium)
            text.alignment = .center
            surface.addSubview(text)
            root.addSubview(surface)
            return (surface, text)
        }
        root.arrange = { size in
            // Share each boundary, including at widths that don't divide evenly.
            var x: CGFloat = 0
            for (i, pair) in layers.enumerated() {
                let edge = (size.width * CGFloat(i + 1) / CGFloat(layers.count)).rounded()
                pair.0.place(x, 0, edge - x, size.height)
                pair.1.place(0, (size.height - 18) / 2, edge - x, 18)
                x = edge
            }
        }
        return ComponentExample(root, widths: 310...ComponentExample.columnWidth) { _, _ in 132 }
    }
}
