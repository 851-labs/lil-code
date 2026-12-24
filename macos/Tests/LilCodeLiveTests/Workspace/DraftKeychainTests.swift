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
    func deniedCredentialsLeaveTheEditorUsableWithoutRepeatedReads(_ route: Route) async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let setup = fixture.setup
        let selection = try fixture.selection(.claude)
        let credentials = Denied()
        let script = ServiceScript([.success(ServiceScript.ready)])
        let service = script.service(credentials: credentials, launch: selection.launch)
        let app = LiveApplication.hidden(root: fixture.root, service: service, setup: setup)
        defer { app.closeHiddenWindows() }
        app.detectProviders = { selection.launch.tools }
        app.didGetStarted = true
        if route != .discover {
            let saved = try await setup.connect(selection, using: SetupPeer(selection))
            if route == .thread {
                app.connect(
                    selection, restoring: true, in: app.startDraft().id,
                    account: saved.accountID, thread: "chosen-thread")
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
        #expect(!buttons.contains { $0.title.localizedCaseInsensitiveContains("keychain") })
        #expect(app.sidebarUpdates == nil && app.windows.isEmpty && app.panel == nil)
        #expect(credentials.reads == 1)
        #expect(await script.calls.count == 1)
        #expect(draft.input.text == "Unsent draft" && draft.surface.input == "Unsent draft")
        #expect(draft.surface.window.firstResponder === editor)
        #expect(draft.input.access == .none && draft.project == nil)
    }
}
