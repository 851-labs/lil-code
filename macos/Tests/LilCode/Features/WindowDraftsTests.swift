import Clocks
import Dependencies
import Foundation
import Observation
import Testing

@testable import LilCodeClient

@MainActor struct WindowDraftsTests {
    private enum Failure: Error { case rejected }

    @MainActor private final class Recorder {
        let clock = TestClock()
        var held = false
        var resume: CheckedContinuation<Void, Never>?
        var rejectSave = false
        var rejectFlush = false
        var events: [String] = []

        func editor(_ value: SavedWindow = .init()) -> WindowDrafts {
            let writer = DraftWriter.persistent(
                save: { try await self.save($0) },
                flush: { try await self.flush() })
            return withDependencies {
                $0.continuousClock = clock
                $0.uuid = .incrementing
            } operation: {
                WindowDrafts(value, writer: writer)
            }
        }

        private func save(_ window: SavedWindow) async throws {
            events.append("start " + window.fresh.text)
            if held {
                held = false
                await withCheckedContinuation { resume = $0 }
            }
            if rejectSave { throw Failure.rejected }
            events.append("finish " + window.fresh.text)
        }

        private func flush() throws {
            events.append("flush")
            if rejectFlush { throw Failure.rejected }
        }
    }

    @Test func permissionsAndSelectionAreCheckedBeforeMutatingTheEditor() throws {
        let editor = Recorder().editor()
        let worktree = ConnectedState.Input(text: "Review", worktree: true, access: .ask)
        #expect(!editor.edit(worktree, in: nil, hasProject: false, canApprove: true))
        #expect(!editor.edit(worktree, in: nil, hasProject: true, canApprove: false))
        #expect(!editor.edit(worktree, in: "other", hasProject: true, canApprove: true))
        #expect(!editor.edit(.init(worktree: true), in: nil, hasProject: true, canApprove: true))
        #expect(editor.revision == 0)
        #expect(editor.edit(worktree, in: nil, hasProject: true, canApprove: true))
        editor.select("reply")
        #expect(editor.edit(.init(worktree: true, access: .ask), in: "reply", hasProject: true, canApprove: true))
        editor.select(nil)
        #expect(editor.input("reply")?.access == SavedDraft.Access.none)
        #expect(editor.input(nil)?.input == worktree)
    }

    @Test func failedValidationRetryAndLateReceiptPreserveExactlyTheRightDraft() throws {
        let editor = Recorder().editor(.init(fresh: .init(text: "caf\u{00E9}", access: .read)))
        #expect(throws: Failure.rejected) {
            try editor.beginSubmission(in: nil, initialModel: "old", headTurnID: nil) { _ -> Void in
                throw Failure.rejected
            }
        }
        #expect(editor.value.fresh.requestID == nil && editor.revision == 0)
        let first = try #require(
            editor.beginSubmission(in: nil, initialModel: "old", headTurnID: nil, prepare: { $0.text }))
        #expect(first.request == "caf\u{00E9}" && first.draft.requestID == UUID(1).uuidString)
        editor.editWhileConnecting("Must not replace a pending request")
        let retry = try #require(
            editor.beginSubmission(in: nil, initialModel: "new", headTurnID: nil, prepare: { $0.text }))
        #expect(retry.draft == first.draft && retry.draft.requestModel == "old")
        var next = first.draft.input
        next.text = "cafe\u{0301}"
        #expect(next.text == first.request && !next.text.utf8.elementsEqual(first.request.utf8))
        #expect(editor.edit(next, in: nil, hasProject: true, canApprove: false))
        #expect(editor.value.fresh.requestID == nil && editor.value.fresh.requestModel == nil)
        #expect(!editor.acknowledge(first.draft, in: nil))
        #expect(!editor.rejectStale(first.draft, in: nil))
        #expect(editor.value.fresh.text.utf8.elementsEqual(next.text.utf8))
    }

    @Test func retryKeepsTheOriginalTurnAndAConflictRequiresNewConsent() throws {
        let editor = Recorder().editor(.init(selected: "t", threads: ["t": .init(text: "Review", access: .edit)]))
        func prepare(_ head: String) throws -> SavedDraft {
            let result = try #require(
                editor.beginSubmission(in: "t", initialModel: "ignored", headTurnID: head, prepare: { $0.text }))
            return result.draft
        }
        let original = try prepare("a")
        let retry = try prepare("b")
        #expect(original == retry && retry.expectedHeadTurnID == "a" && retry.requestModel == nil)
        #expect(editor.rejectStale(original, in: "t"))
        let review = try #require(editor.input("t"))
        #expect(review.text == "Review" && review.access == .none)
        #expect(review.requestID == nil && review.expectedHeadTurnID == nil)
        let replacement = try prepare("b")
        #expect(replacement.requestID != original.requestID && replacement.expectedHeadTurnID == "b")
        editor.select(nil)
        editor.editWhileConnecting("Keep this")
        #expect(editor.acknowledge(replacement, in: "t"))
        #expect(editor.input("t") == nil && editor.value.fresh.text == "Keep this")
    }

    @Test func flushWaitsForEarlierAutosaveEvenWhenTheWriterSuspends() async throws {
        let recorder = Recorder()
        let editor = recorder.editor()
        recorder.held = true
        editor.editWhileConnecting("first")
        await recorder.clock.advance(by: .milliseconds(250))
        try await eventually { recorder.resume != nil }
        editor.editWhileConnecting("last")
        let barrier = Task { try await editor.flush() }
        await Task.megaYield()
        #expect(recorder.events == ["start first"])
        recorder.resume?.resume()
        try await barrier.value
        #expect(recorder.events == ["start first", "finish first", "start last", "finish last", "flush"])
        try await recorder.clock.checkSuspension()
    }

    @Test func theNextAutosaveRecoversFromAWriteFailureWithoutDroppingText() async throws {
        let recorder = Recorder()
        let editor = recorder.editor()
        recorder.rejectSave = true
        editor.editWhileConnecting("first")
        await recorder.clock.advance(by: .milliseconds(250))
        try await eventually { editor.problem }
        #expect(editor.value.fresh.text == "first")
        recorder.rejectSave = false
        editor.editWhileConnecting("second")
        await recorder.clock.advance(by: .milliseconds(250))
        try await eventually { !editor.problem }
        #expect(recorder.events == ["start first", "start second", "finish second"])
        #expect(editor.value.fresh.text == "second")
    }

    @Test func onlyAFailedSaveOrRecoveryInvalidatesSaveStatus() async throws {
        let recorder = Recorder()
        let editor = recorder.editor()
        let changes = LockIsolated(0)
        func observe() {
            withObservationTracking {
                _ = editor.problem
            } onChange: {
                changes.withValue { $0 += 1 }
            }
        }
        observe()
        editor.editWhileConnecting("Not saved")
        #expect(changes.value == 0)
        recorder.rejectFlush = true
        await #expect(throws: Failure.rejected) { try await editor.flush() }
        #expect(editor.problem && changes.value == 1 && editor.value.fresh.text == "Not saved")
        observe()
        recorder.rejectFlush = false
        try await editor.flush()
        #expect(!editor.problem && changes.value == 2)
    }
}
