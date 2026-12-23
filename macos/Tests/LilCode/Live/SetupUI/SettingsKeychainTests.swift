import AppKit
import Synchronization
import Testing

@testable import LilCodeLive

@MainActor
@Suite(.serialized)
struct SettingsKeychainTests {
    private final class Denied: ServiceCredentialsStore {
        private let attempts = Mutex(0)
        var reads: Int { attempts.withLock { $0 } }

        func load(key: String) throws -> Data? {
            attempts.withLock { $0 += 1 }
            throw ServiceFailure.credentials
        }

        func insert(_ data: Data, key: String) throws -> Bool { throw ServiceFailure.credentials }
        func replace(_ data: Data, key: String) throws { throw ServiceFailure.credentials }
    }

    @Test func failedConnectionStaysInTheExistingAccountForm() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        let credentials = Denied()
        let script = ServiceScript(Array(repeating: .success(ServiceScript.ready), count: 3))
        let service = script.service(credentials: credentials, launch: selection.launch)
        let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
        defer { app.closeHiddenWindows() }
        app.detectProviders = { selection.launch.tools }
        let draft = app.startDraft()
        app.showAccounts(in: draft.id)
        await app.opening?.value
        let panel = try #require(app.panel)
        let form = panel.form

        func click(_ button: NSButton, reads: Int) async throws {
            try #require(button.isEnabled && !button.isHidden)
            button.performClick(nil)
            await app.opening?.value
            #expect(credentials.reads == reads)
            #expect(form.status.stringValue == ServiceFailure.credentials.localizedDescription)
            #expect(panel.window.attachedSheet == nil && panel.accountSheet == nil)
        }

        try await click(form.connect, reads: 1)
        form.send(.apiBilling)
        try await click(form.load, reads: 2)
        try await click(form.addAccount, reads: 3)
        #expect(await script.calls.count == 3)
        form.back.performClick(nil)
        #expect(app.panel == nil && app.draftWindows[draft.id] === draft)
    }

    @Test func failedConnectionCanDismissTheAttachedAccountsSheet() async {
        // Ending a native sheet can stop the Swift test runner’s main run loop.
        // Only accept the child’s explicit completion after all three actions.
        await #expect(processExitsWith: .exitCode(42)) {
            try await MainActor.run {
                for action in Dismissal.allCases {
                    try SettingsKeychainTests.dismissSheet(using: action)
                }
                exit(42)
            }
        }
    }

    private enum Dismissal: CaseIterable { case done, escape, commandW }

    private static func dismissSheet(using action: Dismissal) throws {
        _ = NSApplication.shared
        let parent = NSWindow(
            contentRect: NSRect(x: -20_000, y: 0, width: 840, height: 680),
            styleMask: [.titled, .closable], backing: .buffered, defer: false)
        parent.isReleasedWhenClosed = false
        parent.alphaValue = 0
        parent.animationBehavior = .none
        defer { parent.close() }
        var cancellations = 0
        let panel = LocalSetupPanel(
            detected: [.codex: URL(filePath: "/fixture/codex")],
            onLoadAccounts: { _ in }, onConnect: { _ in }, onCancel: { cancellations += 1 })
        defer { panel.close() }
        let sheet = panel.window
        sheet.alphaValue = 0
        sheet.animationBehavior = .none
        panel.showError(ServiceFailure.credentials.localizedDescription)
        panel.show(in: parent)
        try #require(parent.attachedSheet === sheet && sheet.sheetParent === parent)
        try #require(panel.form.status.stringValue == ServiceFailure.credentials.localizedDescription)
        try #require(panel.form.back.isEnabled && panel.form.back.title == "Done")
        panel.shouldDismiss = { false }
        panel.form.back.performClick(nil)
        try #require(parent.attachedSheet === sheet && cancellations == 0)
        panel.shouldDismiss = { true }
        switch action {
        case .done: panel.form.back.performClick(nil)
        case .escape, .commandW:
            let escape = action == .escape
            let value = escape ? "\u{1b}" : "w"
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: escape ? [] : .command,
                    timestamp: 0, windowNumber: sheet.windowNumber, context: nil, characters: value,
                    charactersIgnoringModifiers: value, isARepeat: false, keyCode: escape ? 53 : 13))
            try #require(sheet.performKeyEquivalent(with: event))
        }
        try #require(cancellations == 1)
        try #require(parent.attachedSheet == nil && sheet.sheetParent == nil)
        panel.close()
        try #require(cancellations == 1)
    }

    @Test func failedConnectionStillRequiresFreshBillingConsent() throws {
        _ = NSApplication.shared
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let panel = LocalSetupPanel(
            detected: try fixture.selection().launch.tools, onLoadAccounts: { _ in }, onConnect: { _ in })
        defer { panel.close() }
        let form = panel.form
        form.send(.apiBilling)
        form.load.performClick(nil)
        panel.showAccounts([.init(id: "a", name: "First"), .init(id: "b", name: "Second")])
        form.send(.account("a"))
        form.allow.performClick(nil)
        form.connect.performClick(nil)
        panel.showError(ServiceFailure.credentials.localizedDescription)
        #expect(!form.connect.isEnabled && form.allow.state == .off)
        form.allow.performClick(nil)
        #expect(form.connect.isEnabled)
        form.send(.account("b"))
        #expect(!form.connect.isEnabled && form.allow.state == .off)
    }
}
