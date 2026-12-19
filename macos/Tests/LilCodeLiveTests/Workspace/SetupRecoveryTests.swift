import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized)
struct SetupRecoveryTests {
    private func attempt(_ app: LiveApplication, with fixture: ProviderFixture) async throws -> LocalSetupPanel {
        app.detectProviders = { [.codex: fixture.selection.executable] }
        app.presentSetup(restoring: false)
        try await eventually("Open setup") { app.panel != nil }
        let panel = try #require(app.panel)
        let form = panel.form
        #expect(form.stop.isHidden)
        form.send(.mode(.coding))
        form.send(.project(fixture.selection.project))
        form.trust.performClick(nil)
        form.allow.performClick(nil)
        form.connect.performClick(nil)
        try await eventually("Show the setup result") { app.opening == nil }
        try #require(!form.stop.isHidden && form.stop.isEnabled, Comment(rawValue: form.status.stringValue))
        #expect(form.stop.title == "Stop Local Server…")
        return panel
    }

    /// Supply an older binary when rehearsing a real upgrade. Otherwise use
    /// the bundled helper and omit just the new capabilities in its reply.
    @Test func olderOwnedServerNeedsConfirmationThenExplicitConnect() async throws {
        let fixture = try ProviderFixture()
        let previous = ProcessInfo.processInfo.environment["LIL_CODE_TEST_PREVIOUS_HELPER"]
        let old = LocalService(
            helperURL: previous.map { URL(filePath: $0) } ?? fixture.helper, profileURL: fixture.profile.url,
            credentials: fixture.profile.store, launch: fixture.selection.launch)
        let original = try await old.ensure()
        let id = try #require(original.instanceID)
        let bundled = ServiceHelper(url: fixture.helper)
        let helper = ServiceHelper { args, input in
            guard args.first == "api" else { return try await bundled.invoke(args, input) }
            // End the test at the new handshake. Never inspect a real login.
            guard args.last == "-", args.dropLast().last == "server.hello", args.contains(id)
            else { throw ServiceFailure.denied }
            let reply = try await bundled.invoke(args, input)
            if previous != nil { return reply }
            var hello = try #require(JSONSerialization.jsonObject(with: reply) as? [String: Any])
            hello["capabilities"] = [String]()
            return try JSONSerialization.data(withJSONObject: hello)
        }
        let owner = LocalService(
            helper: helper, target: .profile(fixture.profile), launch: fixture.selection.launch)
        let app = LiveApplication.hidden(root: fixture.root, service: owner, setup: fixture.setup)
        defer { app.closeHiddenWindows() }
        do {
            let panel = try await attempt(app, with: fixture)
            let form = panel.form
            #expect(form.status.stringValue.contains("Update the local server"))
            guard case .ready(let attached) = try await owner.discover() else { throw ServiceFailure.changed }
            #expect(attached.sameInstance(as: original))
            #expect(try fixture.setup.saved() == nil && app.windows.isEmpty)
            panel.presentStop = { _, _, reply in reply(true) }
            form.stop.performClick(nil)
            try await eventually("The original process must report a confirmed stop") { app.opening == nil }
            #expect(form.stop.isHidden && form.connect.isEnabled && form.connect.title == "Connect")
            try #require(try await owner.discover() == .vacant)
            form.connect.performClick(nil)
            try await eventually("Connect explicitly to the bundled server") { app.opening == nil }
            guard case .ready(let next) = try await owner.discover() else { throw ServiceFailure.unavailable }
            #expect(next.deviceID == original.deviceID && next.instanceID != id)
            #expect(form.stop.isHidden && app.windows.isEmpty)
            #expect(try fixture.setup.saved() == nil)
            try await owner.stop(instanceID: #require(next.instanceID))
            try #require(try await owner.discover() == .vacant)
        } catch {
            if case .ready(let current) = try? await owner.discover(), let instance = current.instanceID {
                try? await (instance == id ? old : owner).stop(instanceID: instance)
            }
            throw error
        }
        try FileManager.default.removeItem(at: fixture.root)
    }

    @Test func changingLaunchOptionsPreservesOpenDraftsAndMarkedText() async throws {
        let provider = try ProviderFixture()
        defer { try? FileManager.default.removeItem(at: provider.root) }
        try await RustWorkspace.withWorkspace { fixture in
            let controller = LocalService(
                helperURL: provider.helper, profileURL: fixture.profileURL,
                credentials: fixture.credentials, launch: provider.selection.launch)
            let app = LiveApplication.hidden(root: provider.root, service: controller)
            defer { app.closeHiddenWindows() }
            let access = try await fixture.access()
            try app.open(access, restoring: [])
            let window = try #require(app.windows.values.first)
            window.newWindow()
            try await eventually("Both draft windows should be connected") {
                app.windows.count == 2 && app.windows.values.allSatisfy { $0.display.canSend }
            }
            let second = try #require(app.windows.values.first { $0 !== window })
            window.handle(.edit(nil, .init(text: "first draft")))
            second.handle(.edit(nil, .init(text: "second draft")))
            let panel = try await attempt(app, with: provider)
            let form = panel.form
            #expect(form.status.stringValue.contains("different provider settings"))

            panel.presentStop = { alert, _, reply in
                #expect(alert.buttons.map(\.title) == ["Cancel", "Stop Local Server"])
                #expect(alert.buttons.last?.hasDestructiveAction == true)
                reply(false)
            }
            form.stop.performClick(nil)
            #expect(app.opening == nil && !form.stop.isHidden)
            guard case .ready(let running) = try await controller.discover() else {
                Issue.record("Cancelling must leave the original helper connected")
                return
            }
            #expect(running.instanceID == fixture.instanceID)
            let root = try #require(window.surface.window.contentView as? Content)
            let editor = root.composer.editor
            editor.setMarkedText(
                "に", selectedRange: NSRange(location: 1, length: 0),
                replacementRange: NSRange(location: 0, length: 0))
            try #require(window.surface.composing)
            panel.presentStop = { _, _, reply in reply(true) }
            form.stop.performClick(nil)
            try await eventually("Refuse to pause while composing") { app.opening == nil }
            #expect(window.surface.composing && form.status.stringValue.contains("composing"))
            #expect(try await controller.discover() == .ready(running))
            editor.unmarkText()
            window.handle(.edit(nil, .init(text: "revised draft")))
            form.connect.performClick(nil)
            try await eventually("Repeat the explicit setup check") { app.opening == nil && !form.stop.isHidden }
            form.stop.performClick(nil)
            try await eventually("Wait for the confirmed idle stop") { app.opening == nil }
            #expect(form.status.stringValue.contains("Server stopped"))
            #expect(form.stop.isHidden && form.connect.title == "Connect")
            #expect(try await controller.discover() == .vacant)
            let saved = try await DraftStore(directory: provider.root.appending(path: "drafts")).load(access.scope)
            #expect(saved.first { $0.id == window.id }?.fresh.text == "revised draft")
            #expect(saved.first { $0.id == second.id }?.fresh.text == "second draft")
            #expect(window.surface.input == "revised draft" && second.surface.input == "second draft")
            #expect(!window.locked && !second.locked && !app.safety.frozen && app.reconnecting.isEmpty)
            #expect(try await fixture.service.discover() == .vacant)
        }
    }
}
