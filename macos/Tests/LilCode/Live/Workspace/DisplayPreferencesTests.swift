import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor struct DisplayPreferencesTests {
    @Test func existingAndNewEditorsUseOnlyTheApplicationDefaults() async throws {
        _ = NSApplication.shared
        let fixture = try DraftFixture()
        defer { fixture.remove() }
        let name = "LilCodeDisplayTests.\(UUID())"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        defaults.set(false, forKey: "LilCode.panelAnimations")
        let app = LiveApplication(
            setup: LocalSetup(settingsURL: fixture.root.appending(path: "settings.json")),
            store: fixture.store, preferences: defaults,
            makeService: { _ in preconditionFailure("Opening an editor needs no service") })
        app.presentWindows = false
        defer { app.closeHiddenWindows() }

        let first = app.startDraft()
        let second = app.startDraft(after: first.surface)
        let a = try #require(first.surface.window.contentView as? Content)
        let b = try #require(second.surface.window.contentView as? Content)
        #expect(!a.sidebar.list.animationsEnabled && !b.sidebar.list.animationsEnabled)
        #expect(a.sidebar.showTimestamps && b.sidebar.showTimestamps)
        let editor = b.composer.editor
        editor.insertText("Private draft", replacementRange: editor.selectedRange())
        a.sidebar.toggleProperty(.timestamp)
        let third = app.startDraft(after: second.surface)
        let c = try #require(third.surface.window.contentView as? Content)
        #expect(!c.sidebar.showTimestamps)
        try await eventually("A preference change reaches already mounted editors") {
            !a.sidebar.showTimestamps && !b.sidebar.showTimestamps
        }
        #expect(!DisplayPreferences(defaults: defaults).showTimestamps)
        first.surface.window.close()
        c.sidebar.toggleProperty(.timestamp)
        try await eventually("Closing the first window must not disconnect the others") {
            b.sidebar.showTimestamps && c.sidebar.showTimestamps
        }
        #expect(DisplayPreferences(defaults: defaults).showTimestamps)
        #expect(editor === b.composer.editor && editor.string == "Private draft")
        #expect(first.input.text.isEmpty && second.input.text == "Private draft" && third.input.text.isEmpty)
    }
}
