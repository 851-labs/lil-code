import AppKit
import Testing

@testable import Pixelbook

/// Use the catalog example exactly as the gallery constructs it.
@MainActor
struct ComposerRenderingTests {
    @Test func twoExamplesCanRenderDifferentStatesAndHandleTheirOwnClicks() throws {
        _ = NSApplication.shared
        let story = ComponentStory.composer
        let index = try #require(story.variants.firstIndex(of: "Send and Stop"))
        let left = story.make(index)
        let right = story.make(index)
        var clicks: [String] = []
        left.didChange = { clicks.append("Left " + $0) }
        right.didChange = { clicks.append("Right " + $0) }
        for (example, action) in [(left, "Send"), (right, "Stop")] {
            let buttons = example.view.subviews.compactMap { $0 as? NSButton }
            try #require(buttons.count == 5)
            #expect(buttons.map(\.isEnabled) == [false, true, true, false, false])
            for button in buttons where !button.isEnabled || button.accessibilityLabel() == action {
                button.performClick(nil)
            }
        }
        #expect(clicks == ["Left Send", "Right Stop"])
    }
}
