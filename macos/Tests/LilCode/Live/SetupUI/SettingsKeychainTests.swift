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
