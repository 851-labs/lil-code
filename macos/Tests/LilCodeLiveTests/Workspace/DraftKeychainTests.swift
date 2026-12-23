import AppKit
import Synchronization
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.serialized)
struct DraftKeychainTests {
    private final class Denied: ServiceCredentialsStore {
        private let attempts = Mutex(0)
        var reads: Int { attempts.withLock { $0 } }

        func load(key: String) throws -> Data? {
            attempts.withLock { $0 += 1 }
            throw ServiceFailure.credentials
        }

        func insert(_ data: Data, key: String) -> Bool {
            Issue.record("Denied access must not create another credential")
            return false
        }

        func replace(_ data: Data, key: String) {
            Issue.record("Denied access must not replace a credential")
        }
    }

    enum Route: CaseIterable { case discover, restore, thread }

    @Test(arguments: Route.allCases)
    func onlyTheDraftActionCanRetryBlockedAccess(_ route: Route) async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let selection = try fixture.selection(.claude)
        let silent = Denied()
        let prompt = Denied()
        let credentials = PreviewCredentials(silent: silent, interactive: prompt)
        let script = ServiceScript(Array(repeating: .success(ServiceScript.ready), count: 3))
        let service = script.service(credentials: credentials, launch: selection.launch)
        let app = LiveApplication.hidden(root: fixture.root, service: service, setup: setup)
        defer { app.closeHiddenWindows() }
        app.previewCredentials = credentials
        app.detectProviders = { selection.launch.tools }
        app.didGetStarted = true
        let expected: FirstDraft.KeychainRetry
        if route == .discover {
            expected = .discover
        } else {
            let saved = try await setup.connect(selection, using: SetupPeer(selection))
            let account = route == .thread ? saved.accountID : nil
            let thread = route == .thread ? "chosen-thread" : nil
            expected = .connect(selection, restoring: true, account: account, thread: thread)
            if route == .thread {
                app.connect(selection, restoring: true, in: app.startDraft().id, account: account, thread: thread)
            }
        }
        if route != .thread {
            app.presentSetup(restoring: true)
            await app.opening?.value
        }
        await app.opening?.value
        await app.discovery?.value
        let draft = try #require(app.draftWindows.values.first)
        let composer = try #require((draft.surface.window.contentView as? Content)?.composer)
        let editor = composer.editor
        editor.insertText("Unsent draft", replacementRange: editor.selectedRange())
        let buttons = composer.controls.subviews.compactMap { $0 as? NSButton }
        let retry = try #require(buttons.first { $0.title == "Allow Keychain Access…" })
        #expect(retry.isEnabled && !retry.isHidden)
        #expect(draft.keychainRetry == expected)
        #expect(app.sidebarUpdates == nil && app.windows.isEmpty)
        draft.surface.onIntent(.recover(.refresh))
        await app.discovery?.value
        #expect(silent.reads == 1 && prompt.reads == 0)
        #expect(await script.calls.count == 1)

        retry.performClick(nil)
        draft.surface.onIntent(.recover(.reconnect))
        await app.opening?.value
        await app.discovery?.value
        #expect(await script.calls.count == 2)
        #expect(prompt.reads == 1)
        #expect(draft.keychainRetry == expected)
        #expect(app.sidebarUpdates == nil && app.windows.isEmpty)
        #expect(draft.input.text == "Unsent draft" && draft.surface.input == "Unsent draft")
        #expect(draft.surface.window.firstResponder === editor)

        // An unrelated discovery retry must not borrow this window's approval.
        let other = app.startDraft(after: draft.surface)
        other.keychainBlocked(.discover, needsApproval: false)
        other.surface.onIntent(.recover(.reconnect))
        await app.discovery?.value
        #expect(await script.calls.count == 3)
        #expect(prompt.reads == 1 && draft.keychainRetry == expected)

        draft.notice = nil
        draft.surface.onIntent(.recover(.reconnect))
        #expect(draft.keychainRetry == nil && app.opening == nil && prompt.reads == 1)
    }
}
