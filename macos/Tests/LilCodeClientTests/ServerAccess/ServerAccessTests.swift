import AppKit
import Clocks
import Dependencies
import DependenciesTestSupport
import Testing

@testable import LilCodeClient

struct ServerAccessTests {
    @Test func onlyKnownMethodsFieldsAndGrantsEnableActions() {
        var sample = AccessSample.current.report
        #expect(sample.canRead && sample.canSend(attachments: true) && sample.canSteer)
        sample.capabilities.insert("unknown")
        sample.methods.insert("unknown")
        sample.grants?.insert("unknown")
        #expect(sample.canSend(attachments: true) && sample.canSteer)
        sample.capabilities.remove("turnSteer")
        #expect(!sample.canSteer)
        sample.startFields.remove("requestId")
        #expect(!sample.canSend(attachments: false))
        sample.methods.remove("thread.list")
        #expect(!sample.compatible && !sample.canRead)
        let older = AccessSample.older.report
        #expect(older.canSend(attachments: false) && !older.canSend(attachments: true))
        #expect(!older.canSteer)

        var missing = AccessSample.missingAccess.report
        #expect(missing.access == nil && missing.canRead)
        missing.verifiedRead = false
        #expect(!missing.canRead)
        for kind in [AccessSample.newer, .unfamiliarGrant, .missingAccess, .denied, .offline, .incompatible] {
            var value = kind.report
            value.approval = AccessSample.approval.report.approval
            #expect(!value.canDecide && !value.canSteer && !value.canSend(attachments: false))
            var state = AccessState(value)
            if let id = value.approval?.id {
                #expect(state.reduce(.request(.decide(id, allow: true))) == nil)
                #expect(state.reduce(.request(.decide(id, allow: false))) == nil)
            }
        }
        #expect(!AccessSample.denied.report.canRead)
        #expect(!AccessSample.incompatible.report.canRead)
        #expect(AccessSample.newer.report.canRead)
    }

    @Test func decisionIsExclusiveAndCompletionsRespectReplacement() throws {
        var state = AccessState(AccessSample.approval.report)
        let approval = try #require(state.report.approval)
        #expect(!state.report.idle)
        #expect(state.reduce(.request(.decide(UUID(), allow: true))) == nil)
        let action = AccessState.Request.decide(approval.id, allow: false)
        guard case .run(let first, let input, _) = state.reduce(.request(action)) else {
            Issue.record("Expected a decision request")
            return
        }
        #expect(input == action)
        #expect(state.reduce(.request(action)) == nil)
        #expect(state.reduce(.request(.check)) == nil)
        _ = state.reduce(.replace(AccessSample.denied.report))
        _ = state.reduce(.result(first, AccessSample.current.report))
        #expect(state.report.connection == .denied)
        #expect(state.pending == nil && state.receipt == nil)
        guard case .run(let second, _, _) = state.reduce(.request(.check)) else {
            Issue.record("Expected another check")
            return
        }
        _ = state.reduce(.cancel)
        _ = state.reduce(.result(second, AccessSample.current.report))
        #expect(state.report.connection == .denied && state.pending == nil)
        #expect(AccessSample.update.report.idle)
        #expect(!AccessSample.busy.report.idle)
    }

    @MainActor @Test(.dependency(\.continuousClock, TestClock<Duration>()))
    func settingsFollowsHostAndCancelsTheOldCheck() async throws {
        @Dependency(\.continuousClock, as: TestClock<Duration>.self) var clock
        _ = NSApplication.shared
        let app = Application(workspace: MockWorkspace())
        app.prepare(size: CGSize(width: 1040, height: 720))
        defer { app.window.close() }
        app.root.composer.editor.insertText("My draft", replacementRange: .init(location: 0, length: 0))
        app.root.openSettings(.accounts)
        let content = app.settings.content
        func find<T>(_ type: T.Type, in view: NSView) -> T? {
            view as? T ?? view.subviews.lazy.compactMap { find(type, in: $0) }.first
        }
        let accounts = try #require(find(AccountsView.self, in: content))
        let choice = try #require(find(NSSegmentedControl.self, in: accounts))
        let server = accounts.server
        #expect(server.title.stringValue == "Connected")
        #expect(server.check.sendAction(server.check.action, to: server.check.target))
        #expect(!server.check.isEnabled)
        choice.selectedSegment = 1
        #expect(choice.sendAction(choice.action, to: choice.target))
        #expect(server.check.isEnabled)
        await clock.advance(by: .milliseconds(250))
        try await clock.checkSuspension()
        #expect(server.title.stringValue == "Limited features")
        #expect(app.model.draft.text == "My draft")
        #expect(app.root.composer.editor.string == "My draft")
        #expect(app.model.draft.identity.host == .mac)
    }
}
