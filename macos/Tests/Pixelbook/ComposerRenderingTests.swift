import AppKit
import LilCodeClient
import LilCodeUI
import Testing

@testable import Pixelbook

/// A component example should only need the same access that Pixelbook has.
/// Neither control receives a model, a connection or a fixture workspace.
@MainActor
struct ComposerRenderingTests {
    @Test func twoExamplesCanRenderDifferentStatesAndHandleTheirOwnClicks() throws {
        _ = NSApplication.shared
        func example(_ value: ComposerPrimary) -> ComponentExample {
            let button = ActionButton.circular("arrow.up", tip: "Send")
            let sample = ComponentExample(button) { _, _ in 44 }
            button.renderPrimary(
                value, send: { [weak sample] in sample?.didChange("Send") },
                stop: { [weak sample] in sample?.didChange("Stop") })
            return sample
        }
        let left = example(.send(enabled: true))
        let right = example(.stop(enabled: true))
        let waiting = example(.waitingForApproval)
        var clicks: [String] = []
        left.didChange = { clicks.append("Left " + $0) }
        right.didChange = { clicks.append("Right " + $0) }
        waiting.didChange = { _ in Issue.record("Waiting must not submit") }
        let buttons = [left, right, waiting].compactMap { $0.view as? NSButton }
        try #require(buttons.count == 3)
        for button in buttons { button.performClick(nil) }
        #expect(clicks == ["Left Send", "Right Stop"])
        #expect(!buttons[2].isEnabled)
    }
}
