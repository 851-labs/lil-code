import AppKit
import Dependencies
import DependenciesTestSupport
import MisoSDK
import Testing

@testable import MisoClient
@testable import MisoLive

// These suites wait for a real helper process. Give each test its own request sequence.
func workspaceDependencies(_ values: inout DependencyValues) {
    values.continuousClock = ContinuousClock()
    values.uuid = .incrementing
}

extension RustWorkspace {
    func access() async throws -> WorkspaceAccess {
        try await WorkspaceAccess.open(
            service: service, session: session, projectID: projectID, accountID: accountID, agent: "fake",
            project: "Example", account: "Test fixture", isSubscription: false)
    }

    var draftStore: DraftStore {
        DraftStore(directory: profileURL.deletingLastPathComponent().appending(path: "window-drafts"))
    }
}

@MainActor func eventually(_ reason: String, _ condition: () -> Bool) async throws {
    let clock = ContinuousClock()
    let end = clock.now.advanced(by: .seconds(10))
    while !condition(), clock.now < end {
        try await Task.sleep(for: .milliseconds(20))
    }
    try #require(condition(), Comment(rawValue: reason))
}

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct WindowFlowTests {
    @Test func editorSendsServerIDsAndRestoresSelectionAcrossRestart() async throws {
        _ = NSApplication.shared
        try await RustWorkspace.withWorkspace { fixture in
            let access = try await fixture.access()
            let store = fixture.draftStore
            let feed = access.feed()
            let windows = (0..<4).map { _ in
                LiveWindow(access: access, feed: feed, store: store, saved: .init())
            }
            defer {
                for window in windows {
                    window.disconnect()
                    window.surface.window.close()
                }
            }
            let primary = windows[0]
            let secondary = windows[1]
            let root = try #require(primary.surface.window.contentView as? Content)
            let editor = root.composer.editor
            try await eventually("Four mounted windows should be ready") {
                windows.allSatisfy { $0.display.canSend }
            }
            let text = "A different window’s draft"
            secondary.handle(.edit(nil, .init(text: text)))
            root.model.perform(.access(.ask))
            editor.insertText("ask", replacementRange: .init(location: 0, length: 0))
            #expect(primary.drafts.value.fresh.text == "ask")
            root.composer.send()
            #expect(primary.drafts.value.fresh.requestID == UUID(0).uuidString)
            root.composer.send()
            try await eventually("Server approval should reach the mounted footer") {
                primary.display.canDecide && !primary.busy
            }
            let selected = try #require(primary.drafts.value.selected)
            #expect(primary.surface.input.isEmpty)
            #expect(root.composer.editor === editor)
            try await eventually("Sibling sidebars should agree on the server ID") {
                windows.allSatisfy { $0.snapshot.threads.map(\.threadID) == [selected] }
            }
            #expect(secondary.drafts.value.fresh.text == text)
            #expect(secondary.drafts.value.selected == nil)
            let note = fixture.projectURL.appending(path: "notes.txt")
            try Data("changed in the fixture\n".utf8).write(to: note)
            var confirmed = false
            primary.confirm = { _, prompt, allow, reply in
                #expect(prompt.contains("Record a simulated tool result") && allow)
                confirmed = true
                reply(true)
            }
            root.transcript.footer.primary.performClick(nil)
            try await eventually("The server must acknowledge the approval and saved patch") {
                primary.snapshot.transcripts[selected]?.thread.knownStatus == .completed
                    && primary.display.threads.first?.files.first?.patch.contains("+changed in the fixture")
                        == true
            }
            #expect(confirmed)
            #expect(root.model.current?.entries.count == 3)
            root.toggleChanges()
            #expect(root.changes?.displayedPatch.contains("+changed in the fixture") == true)
            root.toggleChanges()
            #expect(root.model.draft.access == .none)
            root.model.perform(.access(.ask))
            editor.insertText("wait", replacementRange: .init(location: 0, length: 0))
            root.composer.send()
            try await eventually("A running follow-up should enable Stop") {
                primary.display.canStop
                    && primary.snapshot.transcripts[selected]?.entries.last?.replyText == "waiting"
            }
            root.model.perform(.stop)
            try await eventually("Wait for the actual cancelled snapshot") {
                primary.snapshot.transcripts[selected]?.thread.knownStatus == .cancelled && primary.display.canSend
            }
            editor.insertText("draft after Stop", replacementRange: .init(location: 0, length: 0))
            try await primary.drafts.flush()
            try await secondary.drafts.flush()
            primary.disconnect()
            let restored = try await store.load(access.scope)
            let saved = try #require(restored.first { $0.id == primary.id })
            #expect(saved.selected == selected && saved.threads[selected]?.text == "draft after Stop")
            let reopened = LiveWindow(access: access, feed: feed, store: store, saved: saved)
            defer {
                reopened.disconnect()
                reopened.surface.window.close()
            }
            try await eventually("Reopen the saved conversation without repeating a turn") {
                reopened.display.canSend && reopened.surface.input == "draft after Stop"
            }
            #expect(try await fixture.api.readTranscript(id: selected).turns.count == 2)
            #expect(secondary.drafts.value.fresh.text == text)
        }
    }

    @Test func worktreeAndTypingDuringSubmissionKeepNewerInput() async throws {
        _ = NSApplication.shared
        try await RustWorkspace.withWorkspace { fixture in
            let access = try await fixture.access()
            let window = LiveWindow(access: access, feed: access.feed(), store: fixture.draftStore, saved: .init())
            defer {
                window.disconnect()
                window.surface.window.close()
            }
            try await eventually("Ready to send") { window.display.canSend }
            let root = try #require(window.surface.window.contentView as? Content)
            let invalid = SavedDraft(text: "No grant", location: .newWorktree, requestID: UUID().uuidString)
            #expect(throws: ServiceFailure.denied) { try access.prepare(invalid, threadID: nil) }
            root.model.perform(.access(.ask))
            root.model.perform(.location(.worktree))
            root.model.draft.text = "Build it"
            root.model.perform(.send)
            root.model.draft.text = "Keep this"
            try await eventually("One server-owned worktree") {
                !window.busy && window.snapshot.threads.first?.knownStatus == .completed
            }
            let row = try #require(window.snapshot.threads.first)
            #expect(row.location.kind == "newWorktree" && row.access == "edit")
            #expect(window.drafts.value.selected == nil)
            #expect(window.surface.input == "Keep this")
            #expect(window.drafts.value.fresh.requestID == nil)
            #expect(window.snapshot.threads.count == 1)
        }
    }
}
