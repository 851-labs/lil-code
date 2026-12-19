import AppKit
import LilCodeUI
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor
struct SegmentedExamplesTests {
    @Test func examplesKeepTheirOwnSelectionAndResetIndependently() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: CGSize(width: 820, height: 550), story: .segmented)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let sections = gallery.stage.sections
        let picker = try #require(sections.first?.example.view.subviews.first as? SegmentPicker)
        #expect(picker.selectedSegment == 0)

        #expect(picker.label(forSegment: 0) == "Comfortable")
        #expect(picker.label(forSegment: 1) == "Compact")
        #expect(picker.image(forSegment: 0) != nil && picker.image(forSegment: 1) != nil)

        func example(_ name: String) throws -> (NSSegmentedControl, NSTextField) {
            let section = try #require(sections.first { $0.heading.stringValue == name })
            let control = try #require(section.example.view.subviews.first as? NSSegmentedControl)
            return (control, section.feedback)
        }

        let (single, filter) = try example("Single selection")
        single.selectedSegment = 1
        #expect(single.sendAction(single.action, to: single.target))
        #expect(single.selectedSegment == 1 && filter.stringValue == "Unread")
        let (multiple, styles) = try example("Multiple selection")
        multiple.setSelected(false, forSegment: 0)
        #expect(multiple.sendAction(multiple.action, to: multiple.target))
        #expect(!multiple.isSelected(forSegment: 0) && multiple.isSelected(forSegment: 2))
        #expect(styles.stringValue == "Underline")
        let (actions, _) = try example("Momentary actions")
        #expect(actions.trackingMode == .momentary && actions.selectedSegment == -1)
        #expect(
            (0..<actions.segmentCount).compactMap { actions.toolTip(forSegment: $0) } == [
                "Zoom out", "Actual size", "Zoom in",
            ])
        let (destinations, _) = try example("Disabled segments")
        #expect(!destinations.isEnabled(forSegment: 1))
        destinations.selectedSegment = 2
        #expect(destinations.sendAction(destinations.action, to: destinations.target))
        #expect(destinations.selectedSegment == 2 && single.selectedSegment == 1)
        #expect(picker.selectedSegment == 0 && styles.stringValue == "Underline")
        let selected = try #require(sections.first { $0.heading.stringValue == "Single selection" })
        try #require(selected.resetButton).performClick(nil)
        let reset = try #require(gallery.stage.sections.first { $0.heading.stringValue == "Single selection" })
        #expect((reset.example.view.subviews.first as? NSSegmentedControl)?.selectedSegment == 0)
        #expect(reset.feedback.stringValue.isEmpty)
        #expect(!multiple.isSelected(forSegment: 0) && styles.stringValue == "Underline")
        #expect(destinations.selectedSegment == 2 && destinations.window === window)
    }

    @Test func nativeComparisonsFitTheNarrowGuideAndCanBeFoundBySection() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: CGSize(width: 820, height: 550), story: .segmented)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let stage = gallery.stage
        #expect(Catalog.path("segmented-controls").map(\.id) == ["Primitives", "segmented-controls"])
        gallery.navigator.filter("segmented sizes")
        let story = try #require(gallery.navigator.firstResult)
        #expect(story.id == "segmented-controls")
        gallery.navigator.onChoose(story)
        window.layoutIfNeeded()
        let sizeSection = try #require(stage.sections.first { $0.heading.stringValue == "Control sizes" })
        #expect(sizeSection.view.frame.minY - stage.scroll.documentVisibleRect.minY == 20)
        for section in stage.sections {
            let view = section.example.view
            #expect(view.subviews.allSatisfy { view.bounds.contains($0.frame) })
        }
        func controls(_ title: String) -> [NSSegmentedControl] {
            let section = stage.sections.first { $0.heading.stringValue == title }
            return section?.example.view.subviews.compactMap { $0 as? NSSegmentedControl } ?? []
        }
        #expect(
            controls("AppKit styles").map(\.segmentStyle) == [
                .automatic, .rounded, .roundRect, .texturedSquare, .smallSquare, .separated, .texturedRounded,
                .capsule,
            ])
        var sizes: [NSControl.ControlSize] = [.mini, .small, .regular, .large]
        if #available(macOS 26, *) {
            sizes.append(.extraLarge)
            #expect(
                controls("Border shapes").map(\.borderShape) == [
                    .automatic, .capsule, .roundedRectangle, .circle,
                ])
        } else {
            #expect(!story.variants.contains("Border shapes"))
        }
        #expect(controls("Control sizes").map(\.controlSize) == sizes)
    }
}
