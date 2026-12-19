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
                #expect(code.toggle.title == "Show code")
                #expect(code.example.text.string.contains("let "))
                #expect(code.example.text.string.contains("\n"))
                #expect(code.frame.maxY < section.preview.bounds.maxY)
                let control = section.example.view
                #expect(control.convert(control.bounds, to: section.preview).maxY < code.frame.minY)
                let location = control.frame
                code.toggle.invoke()
                stage.layoutSubtreeIfNeeded()
                #expect(code.expanded && code.example.text.isSelectable)
                #expect(!code.example.text.isEditable)
                #expect(code.toggle.title == "Hide code")
                #expect(sections.filter { $0.code?.expanded == true }.count == 1)
                #expect(control.frame == location)
                let content = code.example.text.convert(code.example.text.bounds, to: code)
                #expect(content.height > 0 && code.bounds.contains(content))
                #expect(content.maxY < code.toggle.frame.minY && content.maxX < code.copyButton.frame.minX)
                code.toggle.invoke()
                stage.layoutSubtreeIfNeeded()
                #expect(!code.expanded && control.frame == location)
            }
        }
        stage.mount(.colors, section: 0)
        #expect(stage.sections.allSatisfy { $0.code == nil })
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
        let section = try #require(gallery.stage.sections.first)
        let run = try #require(section.example.view.subviews.compactMap { $0 as? Tool }.first)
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
        #expect(source.frame.height >= wideHeight)
        #expect(run.title == "Stop" && source.expanded)
        gallery.resetPreview()
        window.layoutIfNeeded()
        let next = try #require(gallery.stage.sections.first)
        #expect(next !== section && next.code?.expanded == false)
        #expect(next.example.view.subviews.compactMap { $0 as? Tool }.first?.title == "Run")
    }
}
