import AppKit
import LilCodeUI
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor
struct ControlPreviewTests {
    @Test func everyControlVariantHasIndependentSwiftSource() throws {
        _ = NSApplication.shared
        let controls = try #require(Catalog.sections.first { $0.id == "Primitives" })
        let stage = Stage()
        stage.place(0, 0, 452, 620)
        defer { stage.clear() }
        for story in controls.leaves {
            stage.mount(story, section: 0)
            let sections = stage.sections
            #expect(sections.count == story.variants.count)
            for section in sections {
                let code = try #require(section.code, "Missing source for \(story.id)")
                #expect(!code.expanded)
                #expect(!code.example.text.isSelectable)
                if let reset = section.resetButton { #expect(reset.superview === code) }
                #expect(
                    !code.excerpt.isHidden
                        && code.excerpt.convert(code.excerpt.bounds, to: code).maxY == code.bounds.maxY)
                #expect(code.example.text.convert(code.example.text.bounds, to: code).maxY > code.bounds.maxY)
                // A tall text view can still have empty space below its final line.
                let fullWidth = ExampleSource(code.example.text.string).height(for: 724)
                #expect(fullWidth > code.excerpt.bounds.height, "Short source for \(story.id)")
                #expect(code.excerpt.hitTest(code.excerpt.frame.origin) == nil)
                for button in [code.copyButton, section.resetButton].compactMap({ $0 }) {
                    #expect(button.frame.size == CGSize(width: 34, height: 34))
                    if #available(macOS 26, *) { #expect(button.borderShape == .circle) }
                    #expect(button.bezelStyle != .accessoryBarAction)
                }
                #expect(code.toggle.title == "Show code" && code.toggle.toolTip == nil)
                #expect(code.toggle.accessibilityLabel() == "Show code")
                if #available(macOS 26, *) {
                    #expect(code.toggle.bezelStyle == .glass && code.toggle.borderShape == .capsule)
                }
                #expect(code.example.text.string.contains("let "))
                #expect(code.example.text.string.contains("\n"))
                #expect(code.frame.maxY < section.preview.bounds.maxY)
                let control = section.example.view
                let edge = control.convert(control.bounds, to: section.preview).maxY
                if story.id == ComponentStory.splitter.id {
                    #expect(edge == code.frame.minY)
                } else {
                    #expect(edge < code.frame.minY)
                }
                let location = control.frame
                code.toggle.invoke()
                stage.layoutSubtreeIfNeeded()
                #expect(code.expanded && code.example.text.isSelectable)
                #expect(!code.example.text.isEditable)
                #expect(code.toggle.title == "Hide code" && code.toggle.toolTip == nil)
                #expect(code.toggle.accessibilityLabel() == "Hide code")
                #expect(sections.filter { $0.code?.expanded == true }.count == 1)
                #expect(control.frame == location)
                let content = code.example.text.convert(code.example.text.bounds, to: code)
                #expect(content.height > 0 && code.bounds.contains(content))
                #expect(content.maxY < code.toggle.frame.minY && content.minY > code.copyButton.frame.maxY)
                #expect(code.excerpt.isHidden)
                code.toggle.invoke()
                stage.layoutSubtreeIfNeeded()
                #expect(!code.expanded && control.frame == location)
            }
        }
        stage.mount(.colors, section: 0)
        #expect(stage.sections.allSatisfy { $0.code == nil })
    }

    @Test func materialCardsUseIndependentSwiftExamplesMatchingTheirBlendingModes() throws {
        _ = NSApplication.shared
        let stage = Stage()
        stage.place(0, 0, 940, 720)
        stage.mount(.surfaces, section: 0)
        defer { stage.clear() }
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        try #require(stage.sections.count == 2)
        for (index, section) in stage.sections.enumerated() {
            let code = try #require(section.code)
            #expect(code.example.language == .swift && !code.expanded)
            #expect(section.preview.style == .window && section.preview.sampleHeight == code.frame.minY)
            let materials = section.example.view.subviews.compactMap { $0 as? NSVisualEffectView }
            #expect(materials.map(\.material) == [.sidebar, .windowBackground, .popover])
            let mode: NSVisualEffectView.BlendingMode = index == 0 ? .behindWindow : .withinWindow
            #expect(materials.allSatisfy { $0.blendingMode == mode })
            for width: CGFloat in [320, 640, 819, 820] {
                _ = section.arrange(width: width, available: 680)
                let row = section.example.view
                row.layoutSubtreeIfNeeded()
                #expect(row.frame == CGRect(x: 0, y: 0, width: width, height: code.frame.minY))
                var edge: CGFloat = 0
                for material in materials {
                    #expect(material.frame.minX == edge && material.frame.minY == 0)
                    #expect(material.frame.height == row.bounds.height)
                    #expect(abs(material.frame.width - width / 3) < 1)
                    edge = material.frame.maxX
                }
                #expect(edge == row.bounds.maxX)
            }
            let name = index == 0 ? "behindWindow" : "withinWindow"
            code.copy(to: board)
            let snippet = try #require(board.string(forType: .string))
            #expect(snippet.contains("row.spacing = 0"))
            #expect(snippet.contains("BlendingMode = .\(name)") && snippet.contains("surface.blendingMode = mode"))
            #expect(
                snippet.contains(".sidebar") && snippet.contains(".windowBackground")
                    && snippet.contains(".popover"))
            let frame = section.example.view.frame
            code.toggle.invoke()
            stage.layoutSubtreeIfNeeded()
            #expect(section.example.view.frame == frame && code.example.text.isSelectable)
        }
    }

    @Test func resetIsOnlyAvailableForExamplesWithState() throws {
        let (window, gallery) = galleryWindow(size: CGSize(width: 1050, height: 800), story: .symbols)
        let stage = gallery.stage
        defer {
            stage.clear()
            window.close()
        }
        let staticPages: [ComponentStory] = [
            .symbols, .markdown, .typography, .working, .tooltips, .colors, .surfaces,
        ]
        for story in staticPages + ComponentStory.transcriptBlocks.filter({ $0.id != "activity" }) {
            gallery.choose(story)
            window.layoutIfNeeded()
            #expect(stage.sections.allSatisfy { $0.resetButton == nil }, "\(story.title) shows Reset")
            #expect(stage.resetTarget == nil)
        }
        func availability(_ story: ComponentStory) -> [Bool] {
            gallery.choose(story)
            window.layoutIfNeeded()
            return stage.sections.map { $0.resetButton != nil }
        }
        #expect(availability(.toolbar) == [false, false, true])
        #expect(availability(.approval) == [true, false, true])
        #expect(availability(.failure) == [true, false])
        #expect(availability(.buttons) == ButtonSection.supported.map { $0 != .disabled })
        let activity = try #require(ComponentStory.transcriptBlocks.first { $0.id == "activity" })
        #expect(availability(activity).allSatisfy { $0 })
        #expect(availability(.groupedForm) == [true, false])

        let first = stage.sections[0]
        let second = stage.sections[1]
        #expect(stage.resetTarget === first.resetButton)
        let source = try #require(second.code)
        source.toggle.invoke()
        window.layoutIfNeeded()
        let editor = source.example.text
        #expect(window.makeFirstResponder(editor))
        #expect(!first.view.visibleRect.isEmpty)
        #expect(stage.resetTarget == nil)
        window.makeFirstResponder(nil)
        stage.reveal(1)
        #expect(stage.resetTarget == nil)
    }

    @Test func partialDisclosureMovesFollowingSectionsAndKeepsTheLiveControlInPlace() throws {
        _ = NSApplication.shared
        let stage = Stage()
        stage.place(0, 0, 700, 620)
        defer { stage.clear() }
        stage.mount(.combo, section: 0)
        let first = stage.sections[0]
        let next = stage.sections[1]
        let source = try #require(first.code)
        let control = first.example.view.frame
        let start = source.frame.height
        let excerpt = source.excerpt.frame
        let baseline = next.view.frame.minY
        source.toggle.invoke()
        stage.layoutSubtreeIfNeeded()
        let end = source.frame.height
        let target = source.reveal.target
        // Sample the actual layout on both sides of a reversal without a visible window.
        for fraction: CGFloat in [0.8, 0.25, 0.6, 1] {
            source.reveal.move(to: CGPoint(x: 0, y: target.y * fraction), in: source, animated: false)
            stage.layoutSubtreeIfNeeded()
            let growth = source.frame.height - start
            #expect(abs(growth - (end - start) * fraction) <= 1)
            #expect(next.view.frame.minY == baseline + growth)
            #expect(first.example.view.frame == control && source.excerpt.frame == excerpt)
            #expect(source.example.text.isSelectable == (fraction == 1))
            #expect(source.toggle.frame.maxY == source.bounds.maxY - 14)
        }
        source.toggle.invoke()
        stage.layoutSubtreeIfNeeded()
        #expect(next.view.frame.minY == baseline && source.frame.height == start)
    }

    @Test(arguments: [CGFloat(450), 818])
    func collapsedSourceBlursAcrossBothGuttersAndFadesBeforeTheBottomEdge(width: CGFloat) throws {
        _ = NSApplication.shared
        let source = ExampleSource(String(repeating: "let branch = 42\n", count: 12))
        let preview = SourcePreview(source, name: "", reset: nil)
        let height = preview.arrange(width: width)
        preview.place(0, 0, width, height - 1)
        let excerpt = preview.excerpt.convert(preview.excerpt.bounds, to: preview)
        let text = preview.example.text
        let column = text.convert(text.bounds, to: preview)
        #expect(excerpt.minX == 0 && excerpt.maxX == width)
        #expect(column.minX > 0 && column.minX == width - column.maxX)
        // The sharp frame installed before the async blur must start in the
        // same column as the live text, even before the preview has a window.
        preview.excerpt.updateLayer()
        let contents = try #require(preview.excerpt.layer?.contents)
        try #require(CFGetTypeID(contents as CFTypeRef) == CGImage.typeID)
        let image = NSBitmapImageRep(cgImage: contents as! CGImage)
        let scale = CGFloat(image.pixelsWide) / width
        let firstInk = try #require(
            (0..<image.pixelsWide).first { x in
                (0..<image.pixelsHigh).contains { y in
                    (image.colorAt(x: x, y: y)?.alphaComponent ?? 0) > 0.2
                }
            })
        #expect((column.minX..<(column.minX + 8)).contains(CGFloat(firstInk) / scale))
        let layer = try #require(preview.excerpt.superview?.layer)
        let fade = try #require(layer.mask as? CAGradientLayer)
        #expect(layer.bounds.width == width && fade.frame == layer.bounds)
        let stops = try #require(fade.locations)
        let colors = try #require(fade.colors as? [CGColor])
        #expect(colors.count == stops.count)
        #expect(colors[1].alpha == 1 && stops[1].doubleValue >= 0.4)
        #expect(colors.last?.alpha == 0)
        #expect((stops.last?.doubleValue ?? 1) < 1)
        #expect(zip(colors, colors.dropFirst()).allSatisfy { $0.alpha >= $1.alpha })
        preview.toggle.invoke()
        #expect(layer.mask == nil)
        let expanded = text.convert(text.bounds, to: preview)
        #expect(expanded.width == column.width && expanded.minX == column.minX)
    }

    @Test func togglingAndCopyingKeepLiveButtonsAndResetRebuildsThem() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: CGSize(width: 980, height: 740), story: .buttons)
        let pasteboard = NSPasteboard.withUniqueName()
        defer {
            pasteboard.releaseGlobally()
            gallery.stage.clear()
            window.close()
        }
        let index = try #require(ButtonSection.supported.firstIndex(of: .actions))
        gallery.toggleInspector()
        window.layoutIfNeeded()
        gallery.stage.reveal(index)
        let section = gallery.stage.sections[index]
        let run = try #require(section.example.view.subviews.compactMap { $0 as? ActionButton }.first)
        let source = try #require(section.code)
        #expect(run.title == "Run")
        run.invoke()
        source.copy(to: pasteboard)
        #expect(source.copyButton.icon == "checkmark")
        #expect(pasteboard.string(forType: .string) == source.example.text.string)
        #expect(source.example.text.string.contains("run.invoke"))
        #expect(source.example.text.string.contains("more?.choose"))
        source.toggle.invoke()
        window.layoutIfNeeded()
        let wideHeight = source.frame.height
        window.setContentSize(CGSize(width: 740, height: 640))
        window.layoutIfNeeded()
        #expect(!gallery.sidebarHidden && gallery.navigator.frame.width == 210)
        #expect(source.frame.height >= wideHeight)
        #expect(run.title == "Stop" && source.expanded)
        let sibling = gallery.stage.sections[1].example
        try #require(section.resetButton).performClick(nil)
        window.layoutIfNeeded()
        let next = gallery.stage.sections[index]
        #expect(next === section && next.code === source && source.expanded)
        #expect(gallery.stage.sections[1].example === sibling)
        #expect(run.window == nil)
        #expect(next.example.view.subviews.compactMap { $0 as? ActionButton }.first?.title == "Run")
    }
}
