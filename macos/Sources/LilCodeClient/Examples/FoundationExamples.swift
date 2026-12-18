import AppKit
import LilCodeUI

extension ComponentStory {
    package static let colors = ComponentStory(
        "colors", "Colors", "paintpalette", "Click a system color to copy its current sRGB value."
    ) { _ in
        let entries: [(String, NSColor)] = [
            ("Window", .windowBackgroundColor), ("Control", .controlBackgroundColor),
            ("Text field", .textBackgroundColor), ("Selection", .systemFill),
            ("Primary", .labelColor), ("Secondary", .secondaryLabelColor),
            ("Tertiary", .tertiaryLabelColor), ("Separator", .separatorColor),
            ("Accent", .controlAccentColor), ("Orange", .systemOrange),
            ("Green", .systemGreen), ("Red", .systemRed),
        ]
        let root = ExampleGroup()
        let columns: (CGFloat) -> Int = { $0 >= 560 ? 4 : $0 >= 400 ? 3 : 2 }
        let example = ComponentExample(root, widths: 280...680) { w, _ in CGFloat(12 / columns(w)) * 116 - 20 }
        let swatches = entries.map { name, color in
            let caption = label(name, 13, .labelColor, .regular)
            let swatch = Tool("rectangle.fill", tip: "Copy " + name)
            swatch.isBordered = false
            swatch.imageScaling = .scaleProportionallyUpOrDown
            swatch.symbolConfiguration = NSImage.SymbolConfiguration(paletteColors: [color])
            swatch.invoke = { [weak example, weak swatch] in
                swatch?.effectiveAppearance.performAsCurrentDrawingAppearance {
                    guard let value = color.usingColorSpace(.sRGB) else { return }
                    let channels =
                        [value.redComponent, value.greenComponent, value.blueComponent]
                        + (value.alphaComponent < 1 ? [value.alphaComponent] : [])
                    let hex = "#" + channels.map { String(format: "%02X", Int(($0 * 255).rounded())) }.joined()
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(hex, forType: .string)
                    example?.didChange("Copied " + hex)
                }
            }
            caption.alignment = .center
            root.add(swatch, caption)
            return (swatch, caption)
        }
        root.arrange = { size in
            let count = columns(size.width)
            let step = (size.width + 16) / CGFloat(count)
            for (i, group) in swatches.enumerated() {
                let x = CGFloat(i % count) * step
                let y = CGFloat(i / count) * 116
                group.0.place(x, y, step - 16, 53)
                group.1.place(x - 1, y + 60, step - 16, 18)
            }
        }
        return example
    }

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
