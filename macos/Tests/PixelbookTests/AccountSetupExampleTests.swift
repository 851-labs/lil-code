import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor
@Suite(.dependency(\.uuid, .incrementing))
struct AccountSetupExampleTests {
    @Test func subscriptionAndAPIExamplesShareTheFormButNeverShareConsent() async throws {
        _ = NSApplication.shared
        let story = ComponentStory.accounts
        let index = try #require(story.variants.firstIndex(of: "Account setup"))
        let first = story.make(index)
        let second = story.make(index)
        defer {
            first.stop()
            second.stop()
        }
        var replies: [String] = []
        first.didChange = { replies.append($0) }
        second.didChange = { replies.append($0) }
        func form(_ example: ComponentExample) throws -> AccountSetupForm {
            try #require(example.view.subviews.compactMap { $0 as? AccountSetupForm }.first)
        }
        let subscription = try form(first)
        let api = try form(second)
        #expect(!subscription.isHidden && subscription.connect.isEnabled)
        subscription.connect.performClick(nil)
        #expect(subscription.signIn.isEnabled && subscription.status.stringValue.contains("codex login"))
        #expect(api.signIn.isHidden && api.connect.isEnabled)
        api.providers.selectedSegment = 2
        try #require(api.providers.sendAction(api.providers.action, to: api.providers.target))
        #expect(!api.accounts.isHidden && !api.connect.isEnabled)
        api.load.performClick(nil)
        #expect(api.accounts.numberOfItems == 2)
        api.addAccount.performClick(nil)
        #expect(api.accounts.numberOfItems == 3 && !api.connect.isEnabled)
        api.accounts.selectItem(at: 2)
        try #require(api.accounts.sendAction(api.accounts.action, to: api.accounts.target))
        #expect(!api.connect.isEnabled && api.allow.state == .off)
        api.allow.performClick(nil)
        try #require(api.connect.isEnabled)
        api.connect.performClick(nil)
        #expect(api.isHidden && !subscription.isHidden)
        subscription.signIn.performClick(nil)
        let deadline = ContinuousClock.now + .seconds(2)
        while !subscription.isHidden {
            try #require(ContinuousClock.now < deadline)
            await Task.yield()
        }
        #expect(
            replies == ["Connected to the sample Codex API account", "Connected to the sample Codex subscription"])
        let fresh = story.make(index)
        defer { fresh.stop() }
        let reset = try form(fresh)
        #expect(reset.allow.state == .off && reset.accounts.isHidden && reset.connect.isEnabled)
    }

    @Test func galleryCanResetTheActualFormWithoutOpeningARealPicker() throws {
        _ = NSApplication.shared
        let (window, gallery) = galleryWindow(size: .init(width: 1220, height: 870), story: .accounts)
        defer {
            gallery.stage.clear()
            window.close()
        }
        let index = try #require(ComponentStory.accounts.variants.firstIndex(of: "Account setup"))
        gallery.stage.reveal(index)
        window.layoutIfNeeded()
        let section = gallery.stage.sections[index]
        let form = try #require(section.example.view.subviews.compactMap { $0 as? AccountSetupForm }.first)
        #expect(form.bounds.size == CGSize(width: 500, height: 500))
        #expect(form.connect.keyEquivalent.isEmpty)
        form.providers.selectedSegment = 1
        try #require(form.providers.sendAction(form.providers.action, to: form.providers.target))
        #expect(form.installGuide.isEnabled && !form.connect.isEnabled)
        form.executable.button.performClick(nil)
        #expect(form.connect.isEnabled && form.installGuide.isHidden)
        #expect(window.attachedSheet == nil)
        try #require(section.resetButton).invoke()
        window.layoutIfNeeded()
        #expect(form.window == nil)
        let replacement = try #require(
            gallery.stage.sections[index].example.view.subviews.compactMap { $0 as? AccountSetupForm }.first)
        #expect(replacement !== form && replacement.providers.selectedSegment == 0)
    }
}
