import AppKit
import Testing

@testable import LilCodeClient

@MainActor struct UpdateMenuTests {
    private final class Checks: UpdateCommands {
        var allowQuit = false
        let command = NSMenuItem(title: "Check for Updates…", action: nil, keyEquivalent: "")
        func start() {}
        func makeMenuItem() -> NSMenuItem { command }
        func canTerminate() -> Bool { allowQuit }
    }

    @Test func injectedOnlyForAppAndProtectsTheLastWindow() throws {
        let app = NSApplication.shared
        let original = app.windowsMenu
        defer { app.windowsMenu = original }
        let delegate = Application()
        let sample = try #require(delegate.makeMenus().items.first?.submenu)
        #expect(sample.item(withTitle: "Check for Updates…") == nil)
        let checks = Checks()
        delegate.updates = checks
        let menu = try #require(delegate.makeMenus().items.first?.submenu)
        let visible = menu.items.filter { !$0.isHidden }
        #expect(visible.first?.title == "Settings…")
        #expect(visible.dropFirst().first === checks.command)
        delegate.prepare(size: CGSize(width: 900, height: 600))
        #expect(!delegate.windowShouldClose(delegate.window))
        #expect(delegate.applicationShouldTerminate(app) == .terminateCancel)
        checks.allowQuit = true
        #expect(delegate.windowShouldClose(delegate.window))
        #expect(delegate.applicationShouldTerminate(app) == .terminateNow)
        delegate.window.close()
    }
}
