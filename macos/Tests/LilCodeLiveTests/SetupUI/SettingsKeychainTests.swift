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

    @Test func onlyRepeatingTheBlockedSettingsActionCanPrompt() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        let prompt = Denied()
        let credentials = PreviewCredentials(silent: Denied(), interactive: prompt)
        let script = ServiceScript(Array(repeating: .success(ServiceScript.ready), count: 7))
        let service = script.service(credentials: credentials, launch: selection.launch)
        let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
        defer { app.closeHiddenWindows() }
        app.previewCredentials = credentials
        app.detectProviders = { selection.launch.tools }
        let draft = app.startDraft()
        app.showAccounts(in: draft.id)
        await app.opening?.value
        let panel = try #require(app.panel)
        let form = panel.form

        func click(_ button: NSButton, prompts: Int) async throws {
            try #require(button.isEnabled && !button.isHidden)
            button.performClick(nil)
            await app.opening?.value
            #expect(prompt.reads == prompts)
            #expect(form.status.stringValue.contains("one Keychain item"))
            let action = button.title.replacingOccurrences(of: "…", with: "")
            #expect(form.status.stringValue.contains(action))
            #expect(panel.window.attachedSheet == nil && panel.accountSheet == nil)
        }

        try await click(form.connect, prompts: 0)
        try await click(form.connect, prompts: 1)
        form.send(.apiBilling)
        try await click(form.load, prompts: 1)
        try await click(form.addAccount, prompts: 1)
        try await click(form.addAccount, prompts: 2)
        try await click(form.load, prompts: 2)
        try await click(form.load, prompts: 3)
        #expect(await script.calls.count == 7)
        form.back.performClick(nil)
        #expect(app.panel == nil && prompt.reads == 3 && app.draftWindows[draft.id] === draft)
    }

    @Test func retryStillRequiresBillingConsentAndDoesNotFollowAccountChanges() throws {
        _ = NSApplication.shared
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let prompt = Denied()
        let credentials = PreviewCredentials(silent: Denied(), interactive: prompt)
        let panel = LocalSetupPanel(
            detected: try fixture.selection().launch.tools, onLoadAccounts: { _ in },
            onConnect: { _ in _ = try? credentials.load(key: "fixture") })
        defer { panel.close() }
        let form = panel.form
        form.send(.apiBilling)
        form.load.performClick(nil)
        panel.showAccounts([.init(id: "a", name: "First"), .init(id: "b", name: "Second")])
        form.send(.account("a"))
        form.allow.performClick(nil)
        form.connect.performClick(nil)
        panel.offerKeychainAccess(.connect, using: credentials)
        #expect(!form.connect.isEnabled && form.allow.state == .off && prompt.reads == 0)
        form.allow.performClick(nil)
        #expect(form.connect.isEnabled && prompt.reads == 0)
        form.connect.performClick(nil)
        #expect(prompt.reads == 1)
        panel.offerKeychainAccess(.connect, using: credentials)
        form.send(.account("b"))
        form.allow.performClick(nil)
        form.connect.performClick(nil)
        #expect(prompt.reads == 1)
    }
}
