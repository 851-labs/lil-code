import AppKit
import LilCodeUI

extension ComponentStory {
    package static let typography = ComponentStory(
        "typography", "Typography", "textformat", "Inspect selectable body text, code and syntax highlighting.",
        variants: ["Text", "Code", "Swift"]
    ) { index in
        let samples = [
            Typeset.text(
                "A small change in focus\n\nKeep the same editor when a new thread becomes a conversation. Test the position of the cursor and the range of selected text."
            ),
            Typeset.text(
                "Sources/\n  LilCodeClient/\n    Composer/Composer.swift\n    Transcript/Transcript.swift",
                mono: true),
            Typeset.code("struct Selection {\n    let range: NSRange\n    let thread: UUID\n}", language: "swift"),
        ]
        let view = Reading()
        let sample = samples[index]
        view.display(sample)
        return ComponentExample(view, widths: 248...760) { width, _ in Typeset.size(sample, width: width).height }
    }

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
            let w = floor((size.width - 28) / 3)
            for (i, pair) in layers.enumerated() {
                pair.0.place(CGFloat(i) * (w + 14), 0, w, size.height)
                pair.1.place(0, (size.height - 18) / 2, w, 18)
            }
        }
        return ComponentExample(root, widths: 310...610) { _, _ in 132 }
    }
}
