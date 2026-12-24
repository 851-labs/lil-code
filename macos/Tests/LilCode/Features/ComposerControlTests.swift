import AppKit
import DependenciesTestSupport
import LilCodeUI
import Testing

@testable import LilCodeClient

@MainActor
@Suite(.dependency(\.continuousClock, ContinuousClock()), .dependency(\.uuid, .incrementing))
struct ComposerControlTests {
    @Test func isolatedControlsRenderWithoutAWindowOrModel() {
        _ = NSApplication.shared
        let button = ActionButton.circular("arrow.up", tip: "Send")
        let notice = ActionButton("exclamationmark.circle")
        enum Action { case send, stop, noticeTapped }
        var actions: [Action] = []
        func render(_ value: ComposerPrimary) {
            button.renderPrimary(value, send: { actions.append(.send) }, stop: { actions.append(.stop) })
        }
        notice.invoke = { actions.append(.noticeTapped) }
        render(.send(enabled: true))
        render(.send(enabled: true))
        #expect(actions.isEmpty)
        #expect(button.accessibilityLabel() == "Send")
        button.performClick(nil)
        render(.stop(enabled: true))
        #expect(button.accessibilityLabel() == "Stop")
        button.performClick(nil)
        render(.waitingForApproval)
        #expect(!button.isEnabled)
        #expect(button.toolTip == "Respond to the pending request first")
        button.performClick(nil)
        notice.renderNotice(.init(title: "Retry", action: .recover(.retry), inline: true))
        #expect(!notice.isHidden && notice.accessibilityLabel() == "Retry")
        notice.performClick(nil)
        notice.renderNotice(nil)
        #expect(notice.isHidden && !notice.isEnabled)
        notice.performClick(nil)
        #expect(actions == [.send, .stop, .noticeTapped])
    }

    @Test func mountedButtonUsesRealSendAndStopWithoutLosingNextDraft() throws {
        _ = NSApplication.shared
        let client = ControlledClient()
        let model = ConversationModel(client: client)
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 900, height: 640))
        defer {
            for stream in client.streams { stream.finish() }
            window.close()
        }
        let composer = root.composer
        let button = try #require(
            composer.controls.subviews.compactMap { $0 as? NSButton }.first { $0.accessibilityLabel() == "Send" })
        #expect(!button.isEnabled)
        composer.editor.insertText("First 🌿", replacementRange: .init(location: 0, length: 0))
        try #require(button.isEnabled)
        button.performClick(nil)
        #expect(client.calls.count == 1)
        #expect(model.current?.phase == .streaming)
        #expect(composer.editor.string.isEmpty)
        try #require(button.isEnabled && button.accessibilityLabel() == "Stop")
        composer.editor.insertText("Next", replacementRange: .init(location: 0, length: 0))
        button.performClick(nil)
        #expect(model.current?.phase == .idle)
        #expect(client.calls.count == 1)
        #expect(model.draft.text == "Next" && composer.editor.string == "Next")
        #expect(button.isEnabled && button.accessibilityLabel() == "Send")
    }

    /// Opt in on a keyboard layout where Option-E starts an acute accent.
    /// Route Quartz events directly to this editor, never the user's focused app.
    @Test(.enabled(if: ProcessInfo.processInfo.environment["LIL_CODE_TEST_DEAD_KEY"] == "1"))
    func nativeDeadKeySurvivesRefreshAndOnlyTheCommittedTextCanSend() throws {
        _ = NSApplication.shared
        let client = ControlledClient()
        let model = ConversationModel(client: client)
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 840, height: 600))
        defer {
            for stream in client.streams { stream.finish() }
            window.close()
        }
        let editor = root.composer.editor
        try #require(window.makeFirstResponder(editor))
        let context = try #require(editor.inputContext)
        context.activate()
        defer { context.deactivate() }
        func pressE(_ flags: CGEventFlags) throws {
            let quartz = try #require(CGEvent(keyboardEventSource: nil, virtualKey: 14, keyDown: true))
            quartz.flags = flags
            let event = try #require(NSEvent(cgEvent: quartz))
            try #require(context.handleEvent(event))
        }
        try pressE(.maskAlternate)
        try #require(editor.hasMarkedText())
        let marked = editor.markedRange()
        model.perform(.access(.readOnly))
        root.composer.send()
        #expect(editor.hasMarkedText() && editor.markedRange() == marked)
        #expect(client.calls.isEmpty)
        try pressE([])
        try #require(!editor.hasMarkedText() && editor.string == "é")
        try #require(model.draft.text == "é")
        root.composer.send()
        #expect(client.calls.count == 1)
        #expect(model.current?.submitted?.text == "é")
        #expect(editor.string.isEmpty)
    }

    @Test func recoveryIsRecheckedWhenAWindowBecomesLocked() throws {
        var state = ConnectedState(project: "Example", provider: "Sample", accountID: "a", accountName: "Local")
        state.notice = "Refresh"
        state.recovery = .refresh
        let connection = WindowConnection(state)
        var requests = 0
        connection.send = { intent in
            if case .recover(.refresh) = intent { requests += 1 } else { Issue.record("Unexpected recovery") }
        }
        let model = ConversationModel(connection: connection)
        let shown = try #require(model.composerNotice)
        #expect(shown == .init(title: "Refresh", action: .recover(.refresh), inline: true))
        model.followComposerNotice(shown) { Issue.record("Unexpected navigation") }
        #expect(requests == 1)
        connection.state.recovery = .reconnect
        model.followComposerNotice(shown) { Issue.record("Unexpected navigation") }
        #expect(requests == 1)
        connection.state.recovery = .refresh
        connection.state.locked = true
        model.followComposerNotice(shown) { Issue.record("Unexpected navigation") }
        #expect(model.composerNotice == .init(title: "Refresh", action: nil, inline: true))
        #expect(requests == 1)
    }

    @Test func disconnectedSampleAsksTheHostForAccounts() throws {
        let model = ConversationModel(client: ControlledClient())
        #expect(model.composerNotice == nil)
        let identity = model.draft.identity
        model.perform(.connection(identity.accountID, identity.host, false))
        let shown = try #require(model.composerNotice)
        #expect(shown.action == .accounts)
        var opened = 0
        model.followComposerNotice(shown) { opened += 1 }
        #expect(opened == 1)
    }
}
