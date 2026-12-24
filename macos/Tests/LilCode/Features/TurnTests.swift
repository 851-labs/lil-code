import AppKit
import DependenciesTestSupport
import LilCodeUI
import Synchronization
import Testing

@testable import LilCodeClient

/// Scripted replies sleep once per word. Advance each delay and yield to
/// the consumer once, without scheduling background jobs for every word.
final class ScriptClock: Clock {
    private let instant = Mutex(ContinuousClock.now)
    var now: ContinuousClock.Instant { instant.withLock { $0 } }
    var minimumResolution: Duration { .nanoseconds(1) }

    func sleep(until deadline: ContinuousClock.Instant, tolerance: Duration?) async throws {
        try Task.checkCancellation()
        instant.withLock { $0 = max($0, deadline) }
        await Task.yield()
        try Task.checkCancellation()
    }
}

@MainActor
final class ControlledClient: ConversationSamples {
    let fixture = MockClient()
    var projects: [String] { fixture.projects }
    func branches(in project: String) -> [String] { fixture.branches(in: project) }
    var accounts: [Account] { fixture.accounts }
    var history: [Conversation] = []
    var calls: [Turn] = []
    var streams: [AsyncStream<Event>.Continuation] = []

    func run(_ turn: Turn) -> AsyncStream<Event> {
        let (stream, sender) = AsyncStream<Event>.makeStream()
        calls.append(turn)
        streams.append(sender)
        return stream
    }
}

@MainActor
func eventually(_ check: () -> Bool) async throws {
    let deadline = ContinuousClock.now + .seconds(5)
    while !check() && ContinuousClock.now < deadline {
        try await Task.sleep(for: .milliseconds(1))
    }
    try #require(check())
}

@MainActor
@Suite(.dependency(\.uuid, .incrementing))
struct TurnTests {
    @Test func growingReplyPreservesSnapshotsAndStartsANewBlockAfterTools() throws {
        let lead = String(repeating: "Swift 🐈 ", count: 1_000)
        var thread = Conversation(project: "Test", title: "Long answer")
        _ = thread.apply(.delta(lead))
        let saved = thread
        let id = try #require(saved.entries.last?.id)
        for _ in 0..<300 { _ = thread.apply(.delta("e\u{301}")) }
        #expect(saved.entries.count == 1 && saved.entries[0].block == .reply(lead))
        #expect(thread.entries.count == 1 && thread.entries[0].id == id)
        guard case .reply(let text) = thread.entries[0].block else {
            Issue.record("Reply changed type")
            return
        }
        #expect(text.utf8.elementsEqual((lead + String(repeating: "e\u{301}", count: 300)).utf8))
        _ = thread.apply(.append(.status("Tool finished")))
        _ = thread.apply(.delta("Next"))
        #expect(thread.entries.suffix(2).map(\.block) == [.status("Tool finished"), .reply("Next")])
        #expect(thread.entries.last?.id != id)
    }

    @Test func startingAnotherThreadDuringAReplyKeepsBothStreamsInScope() async throws {
        let client = ControlledClient()
        let model = ConversationModel(client: client)
        model.draft.text = "First"
        model.perform(.send)
        let first = try #require(model.selected)
        client.streams[0].yield(.delta("A"))
        try await eventually { model.current?.entries.last?.block == .reply("A") }
        model.perform(.new(model.projects[1]))
        model.draft.text = "Second"
        model.perform(.send)
        let second = try #require(model.selected)
        #expect(first != second && model.threads.first?.id == second)
        client.streams[0].yield(.delta("B"))
        client.streams[1].yield(.delta("C"))
        client.streams[1].yield(.delta("D"))
        for stream in client.streams { stream.finish() }
        try await eventually { model.threads.allSatisfy { $0.phase == .idle } }
        #expect(model.current?.entries.last?.block == .reply("CD"))
        #expect(model.threads.first { $0.id == first }?.entries.last?.block == .reply("AB"))
    }

    @Test func approvalAndRetryUseTheSameButtonRolesAtEveryWidth() throws {
        _ = NSApplication.shared
        let footer = TurnFooter()
        let request = Approval(action: "Run swift test", folder: "Fieldbook", serverID: "pending")
        var responses = [Bool]()
        var retries = 0
        footer.onDecision = { _, allow in responses.append(allow) }
        footer.onRetry = { retries += 1 }
        footer.show(.waiting(request), agent: "Codex")
        let allow = footer.primary
        let decline = footer.secondary
        #expect(allow.role == .primary && allow.bezelColor == .controlAccentColor)
        #expect(decline.role == .destructive && decline.bezelColor == .systemRed)
        #expect(!allow.hasDestructiveAction && decline.hasDestructiveAction)
        #expect(allow.title == "Review and Allow…" && decline.title == "Review and Decline…")
        for width: CGFloat in [736, 410, 300, 392, 736] {
            footer.place(0, 0, width, footer.height(for: width))
            footer.layoutSubtreeIfNeeded()
            for button in [allow, decline] {
                #expect(button.controlSize == .large)
                if #available(macOS 26, *) { #expect(button.borderShape == .capsule) }
                #expect(button.accessibilityLabel() == button.title && button.keyEquivalent.isEmpty)
                #expect(footer.bounds.contains(button.frame) && button.frame.minY >= 86)
                #expect(button.frame.width >= button.fitted)
            }
            #expect(!allow.frame.intersects(decline.frame))
        }
        footer.show(.waiting(request), agent: "Codex", available: false)
        for button in [allow, decline] {
            #expect(!button.isEnabled)
            button.invoke()
        }
        #expect(responses.isEmpty)
        footer.show(.failed("Connection closed"), agent: "Codex")
        #expect(allow.title == "Retry" && allow.accessibilityLabel() == "Retry" && decline.isHidden)
        #expect(allow.role == .primary && allow.isEnabled)
        allow.invoke()
        #expect(retries == 1 && responses.isEmpty)
    }

    @Test func stopIgnoresLateOutputWhileOtherThreadFinishes() async throws {
        let client = ControlledClient()
        let model = ConversationModel(client: client)
        model.draft.text = "first"
        model.perform(.send)
        let first = try #require(model.selected)
        client.streams[0].yield(.delta("partial"))
        try await eventually { model.current?.entries.last?.block == .reply("partial") }
        model.perform(.new(model.projects[1]))
        model.draft.text = "second"
        model.perform(.send)
        let second = try #require(model.selected)
        model.perform(.select(first))
        model.draft.text = "follow-up"
        model.perform(.send)
        #expect(client.calls.count == 2)
        #expect(model.draft.text == "follow-up")
        model.perform(.stop)
        model.perform(.send)
        client.streams[0].yield(.delta("stale"))
        client.streams[0].finish()
        client.streams[1].yield(.delta("background"))
        client.streams[1].finish()
        client.streams[2].yield(.delta("new"))
        client.streams[2].yield(.delta(" answer"))
        client.streams[2].finish()
        try await eventually { model.threads.allSatisfy { $0.phase == .idle } }
        #expect(model.selected == first)
        #expect(
            model.current?.entries.map(\.block) == [
                .prompt("first"), .reply("partial"), .status("Stopped"), .prompt("follow-up"),
                .reply("new answer"),
            ])
        #expect(model.threads.first(where: { $0.id == second })?.unread == true)
        model.perform(.select(second))
        #expect(model.current?.entries.last?.block == .reply("background"))
        #expect(model.current?.unread == false)
    }

    @Test func decisionDoesNotSubmitDraftOrReplayOldConsent() async throws {
        let client = ControlledClient()
        let model = ConversationModel(client: client)
        model.perform(.access(.ask))
        model.draft.text = "test"
        model.perform(.send)
        let id = try #require(model.selected)
        let request = Approval(action: "Add a test", folder: "sample")
        client.streams[0].yield(.request(request))
        try await eventually { model.current?.phase == .waiting(request) }
        model.draft.text = "private next draft"
        model.perform(.access(.readOnly))
        model.perform(.new(model.project))
        model.perform(.respond(id, request, true))
        #expect(client.calls.count == 1)
        model.perform(.select(id))
        model.perform(.connection("work", .mac, false))
        model.perform(.respond(id, request, true))
        #expect(client.calls.count == 1)
        model.perform(.connection("work", .mac, true))
        model.perform(.respond(id, request, false))
        model.perform(.respond(id, request, true))
        #expect(client.calls.count == 2)
        #expect(client.calls.last?.input.text == "")
        #expect(client.calls.last?.input.access == .ask)
        #expect(client.calls.last?.decision?.1 == false)
        let next = Approval(action: "Add a test", folder: "sample")
        client.streams[1].yield(.request(next))
        try await eventually { model.current?.phase == .waiting(next) }
        model.perform(.respond(id, request, true))
        #expect(client.calls.count == 2)
        model.perform(.respond(id, next, true))
        #expect(client.calls.count == 3)
        #expect(model.draft.text == "private next draft")
        #expect(model.draft.access == .readOnly)
        client.streams[2].finish()
        try await eventually { model.current?.phase == .idle }
    }

    @Test(arguments: [false, true])
    func failureRetryUsesSubmittedInput(shared: Bool) async throws {
        let client = ControlledClient()
        let model =
            shared
            ? MockWorkspace(conversations: client).makeModel(grant: "sample")
            : ConversationModel(client: client)
        model.draft.text = "before"
        model.perform(.send)
        let id = try #require(model.selected)
        client.streams[0].yield(.failed("Lost simulation"))
        client.streams[0].yield(.delta("after failure"))
        client.streams[0].finish()
        try await eventually { model.current?.phase == .failed("Lost simulation") }
        model.draft.text = "after"
        model.perform(.retry(id))
        model.perform(.retry(id))
        #expect(client.calls.count == 2)
        #expect(client.calls.last?.input.text == "before")
        #expect(model.draft.text == "after")
        client.streams[1].yield(.delta("success"))
        client.streams[1].finish()
        try await eventually { model.current?.phase == .idle }
        #expect(
            model.current?.entries.map(\.block) == [.prompt("before"), .status("Retrying"), .reply("success")])
        #expect(model.draft.text == "after")
    }

    @Test func closingAPrivateWindowEndsItsStream() async throws {
        let client = ControlledClient()
        var model: ConversationModel? = ConversationModel(client: client)
        model?.draft.text = "private"
        model?.perform(.send)
        let stream = try #require(client.streams.first)
        let released = { [weak model] in model == nil }
        model = nil
        #expect(released())
        try await eventually {
            if case .terminated = stream.yield(.delta("late")) { return true }
            return false
        }
    }

    @Test(.dependency(\.continuousClock, ScriptClock()), arguments: [true, false])
    func scriptedWorkflow(approve: Bool) async throws {
        _ = NSApplication.shared
        let model = ConversationModel(client: MockClient())
        let content = Content(model: model)
        let window = makeWindow(content: content, size: .init(width: 1160, height: 780))
        let editor = content.composer.editor
        model.perform(.access(.ask))
        model.perform(.location(.worktree))
        editor.insertText("add a test", replacementRange: NSRange(location: 0, length: 0))
        content.composer.send()
        #expect(editor.string.isEmpty)
        #expect(model.current?.phase == .streaming)
        #expect(window.firstResponder === editor)
        try await eventually {
            if case .waiting = model.current?.phase { return true }
            return false
        }
        guard case .waiting(let request) = model.current?.phase else { return }
        #expect(request.folder == "~/Worktrees/lil-code-demo")
        #expect(!content.transcript.footer.isHidden)
        editor.insertText("next", replacementRange: NSRange(location: 0, length: 0))
        let footer = content.transcript.footer
        let decision = approve ? footer.primary : footer.secondary
        #expect(decision.sendAction(decision.action, to: decision.target))
        try await eventually { model.current?.phase == .idle }
        #expect(footer.isHidden)
        #expect(editor.string == "next")
        #expect(window.firstResponder === editor)
        #expect(!window.isVisible)
        guard case .reply(let result) = model.current?.entries.last?.block else {
            Issue.record("Missing outcome")
            return
        }
        #expect(result.contains(approve ? "approved" : "skipped"))
        model.perform(.access(.readOnly))
        content.composer.send()
        try await eventually { model.current?.phase == .idle }
        guard case .reply(let answer) = model.current?.entries.last?.block else {
            Issue.record("Missing read-only reply")
            return
        }
        #expect(answer.contains(" Read-only"))
    }
}
