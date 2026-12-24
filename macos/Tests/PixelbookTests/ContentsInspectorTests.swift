import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeUI
@testable import Pixelbook

@MainActor
struct ContentsInspectorTests {
    @Test func windowsKeepIndependentPickersAndContents() throws {
        _ = NSApplication.shared
        let size = CGSize(width: 1220, height: 870)
        let (first, guide) = galleryWindow(size: size, story: .markdown)
        let (second, reference) = galleryWindow(size: size, story: .symbols)
        defer {
            guide.stage.clear()
            reference.stage.clear()
            first.close()
            second.close()
        }
        let picker = try #require(reference.picker)
        guide.toggleInspector()
        guide.choose(.symbols)
        guide.choose(.surfaces)
        reference.choose(.markdown)
        #expect(!guide.showsInspector && reference.showsInspector)
        #expect(guide.picker == nil && reference.picker == nil)
        #expect(picker.window == nil)
        #expect(guide.inspector.list.items.count == ComponentStory.surfaces.variants.count)
        #expect(reference.inspector.list.items.count == MarkdownSample.all.count)
    }

    private func press(_ code: UInt16, in window: NSWindow) throws {
        let event = try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: "",
                charactersIgnoringModifiers: "", isARepeat: false, keyCode: code))
        try #require(window.firstResponder).keyDown(with: event)
    }

    @Test func contentsFollowTheScrollAndNavigateMountedMarkdownByKeyboard() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: CGSize(width: 1230, height: 890), story: .markdown)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let stage = gallery.stage
        let contents = gallery.inspector.list
        let toggle = gallery.inspectorToggle
        let index = try #require(ComponentStory.markdown.variants.firstIndex(of: "Nested lists"))
        let section = stage.sections[index]
        let source = try #require(section.code)
        #expect(gallery.showsInspector && toggle.accessibilityLabel() == "Hide Table of Contents")
        #expect(!gallery.inspector.isHidden && !gallery.sidebarHidden)
        toggle.performClick(nil)
        window.layoutIfNeeded()
        #expect(!gallery.showsInspector && toggle.accessibilityLabel() == "Show Table of Contents")
        #expect(toggle.toolTip?.contains(Shortcut.inspector.hint) == true)
        #expect(Shortcut.commands(in: .pixelbook).contains(.inspector))
        gallery.choose(.markdown, section: index)
        window.layoutIfNeeded()
        let selection = NSRange(location: 2, length: 4)
        window.makeFirstResponder(source.example.text)
        source.example.text.setSelectedRange(selection)
        toggle.performClick(nil)
        window.layoutIfNeeded()
        #expect(gallery.showsInspector && toggle.accessibilityLabel() == "Hide Table of Contents")
        #expect(window.firstResponder === contents && contents.selectedID == index)
        #expect(contents.accessibilityLabel() == "Table of Contents")
        #expect(section.view.convert(section.view.bounds, to: gallery).minY == gallery.backdrop.frame.maxY + 20)
        try press(125, in: window)
        #expect(contents.selectedID == index + 1)
        try press(126, in: window)
        #expect(contents.selectedID == index)
        #expect(source.expanded && stage.sections[index] === section)
        #expect(source.example.text.selectedRange() == selection)
        try press(119, in: window)
        let last = try #require(stage.sections.last?.view)
        #expect(contents.selectedID == stage.sections.count - 1)
        #expect(last.convert(last.bounds, to: gallery).minY == gallery.backdrop.frame.maxY + 20)
        try press(115, in: window)
        #expect(contents.selectedID == 0 && stage.scroll.documentVisibleRect.minY == 0)

        // A manual scroll updates the highlight without snapping to the
        // heading or taking the keyboard away from the main sidebar.
        window.makeFirstResponder(gallery.navigator.list)
        let y = section.view.frame.minY + 27
        stage.scroll.contentView.scroll(to: CGPoint(x: 0, y: y))
        stage.scroll.reflectScrolledClipView(stage.scroll.contentView)
        #expect(contents.selectedID == index && stage.scroll.documentVisibleRect.minY == y)
        #expect(window.firstResponder === gallery.navigator.list)
        let before = section.view.convert(section.view.bounds, to: gallery).minY
        gallery.toggleInspector()
        window.layoutIfNeeded()
        #expect(section.view.convert(section.view.bounds, to: gallery).minY == before)
        #expect(source.expanded && stage.sections[index] === section)
        #expect(source.example.text.selectedRange() == selection)
    }

    @Test func compactWindowTradesPanesAndRestoresTheSectionWhenItWidens() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: CGSize(width: 820, height: 550), story: .markdown)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let contents = gallery.inspector.list
        #expect(gallery.showsInspector && window.initialFirstResponder === contents)
        let last = try #require(contents.items.last?.id)
        contents.activate(last)
        window.layoutIfNeeded()
        #expect(gallery.sidebarHidden && gallery.navigator.isHidden && !gallery.inspector.isHidden)
        #expect(gallery.stage.frame.minX == 0 && gallery.stage.frame.width >= 542)
        #expect(gallery.stage.frame.maxX == gallery.inspector.frame.minX)
        #expect(contents.selectedID == last && contents.row(for: last)?.visibleRect.isEmpty == false)
        window.setContentSize(CGSize(width: 1230, height: 890))
        window.layoutIfNeeded()
        #expect(!gallery.sidebarHidden && gallery.showsInspector)
        let view = gallery.stage.sections[last].view
        #expect(contents.selectedID == last)
        #expect(view.convert(view.bounds, to: gallery).minY == gallery.backdrop.frame.maxY + 20)
        let divider = gallery.inspectorDivider
        let original = divider.frame.midX
        divider.resize(310)
        window.layoutIfNeeded()
        #expect(gallery.inspector.frame.width == 310 && gallery.stage.frame.maxX == divider.frame.midX)
        #expect(gallery.backdrop.frame.maxX == divider.frame.midX)
        #expect(gallery.toolbarControls.contains(divider) && !divider.isHidden)
        #expect(
            contents.selectedID == last
                && view.convert(view.bounds, to: gallery).minY == gallery.backdrop.frame.maxY + 20)
        divider.reset()
        window.layoutIfNeeded()
        #expect(divider.frame.midX == original)
        window.setContentSize(CGSize(width: 820, height: 550))
        window.layoutIfNeeded()
        gallery.focusSearch()
        window.layoutIfNeeded()
        #expect(!gallery.sidebarHidden && !gallery.showsInspector)
        #expect(gallery.navigator.search.currentEditor() === window.firstResponder)
        #expect(contents.selectedID == last)
    }

    @Test func contentsPreferenceSurvivesSingleExamplesAndPaletteSearch() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: CGSize(width: 1220, height: 870), story: .surfaces)
        defer {
            gallery.stage.clear()
            window.close()
        }
        #expect(gallery.showsInspector)
        let contents = gallery.inspector.list
        contents.activate(1)
        #expect(contents.items.map(\.title) == ["Behind window", "Within window"])
        #expect(contents.selectedID == 1)
        gallery.choose(.symbols)
        window.layoutIfNeeded()
        #expect(gallery.picker != nil && gallery.inspectorToggle.isHidden && gallery.inspector.isHidden)
        #expect(contents.items.isEmpty && window.firstResponder !== contents)
        gallery.toggleInspector()
        #expect(!gallery.showsInspector)
        gallery.openPalette()
        gallery.palette.filter("Markdown nested lists")
        gallery.palette.execute()
        window.layoutIfNeeded()
        #expect(gallery.story.id == ComponentStory.markdown.id && gallery.showsInspector)
        let index = try #require(contents.selectedID)
        #expect(contents.items[index].title == "Nested lists")
        #expect(!gallery.inspector.isHidden && gallery.picker == nil)
        gallery.toggleInspector()
        gallery.choose(.surfaces)
        #expect(!gallery.showsInspector && gallery.inspector.isHidden)
    }

    @Test func navigationExampleCanMoveUpToProjectsAndBackToNotes() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: CGSize(width: 820, height: 550), story: .navigationList)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let list = try #require(gallery.stage.sections.first?.example.view as? NavigationList<String>)
        window.makeFirstResponder(list)
        try press(126, in: window)
        #expect(list.row(for: "projects")?.isAccessibilitySelected() == true)
        #expect(list.selectedID == "Notes" && list.items.count == 4)
        try press(125, in: window)
        #expect(list.row(for: "Notes")?.isAccessibilitySelected() == true)
    }
}
