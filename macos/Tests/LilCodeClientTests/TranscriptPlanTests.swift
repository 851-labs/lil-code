import Foundation
import Testing

@testable import LilCodeClient

extension TranscriptNode {
    fileprivate var title: String? {
        if case .line(let line) = body { return line.title }
        return nil
    }
    fileprivate var icon: String? {
        if case .line(let line) = body { return line.symbol }
        return nil
    }
}

struct TranscriptPlanTests {
    private func call(_ kind: ToolCall.Kind, group: String? = nil, detail: String? = nil) -> Entry {
        Entry(.work(.call(ToolCall(kind, detail: detail, group: group))))
    }
    private let prompt = Entry(.prompt("Find an option"), turn: .init(outcome: .completed, elapsed: 45))
    private let progress = Entry(.work(.progress("I’ll check the options.")))
    private let answer = Entry(.reply("Here is **the answer**."))

    @Test func twoLevelsOfWorkNeverHideTheAnswer() throws {
        let queries = (1...9).map { call(.searchWeb("Query \($0)")) }
        let chat = Conversation(
            project: "Example", title: "Search", entries: [prompt, progress] + queries + [answer])
        let plan = TranscriptPlan(chat)
        var choices = TranscriptChoices()
        let initial = plan.rows()
        try #require(initial.count == 4)
        #expect(initial[1].node.title == "Worked for 45s")
        #expect(initial[1].expanded == false)
        let work = initial[1].id
        choices.reduce(.expand(work, true))
        let opened = plan.rows(choices)
        try #require(opened.count == 6)
        #expect(opened[2].id.entry == progress.id)
        #expect(opened[3].node.title == "Searched the web 9 times")
        #expect(opened[3].expanded == false)
        let group = opened[3].id
        choices.reduce(.expand(group, true))
        let all = plan.rows(choices)
        #expect(all.filter { $0.parent == group }.map(\.id.entry) == queries.map(\.id))
        #expect(all.filter { $0.parent == group }.allSatisfy { $0.node.icon == "magnifyingglass" })
        #expect(all.filter { $0.id.entry == answer.id }.map(\.id) == [initial[2].id])
        guard case .actions(let source) = initial.last?.node.body else {
            Issue.record("Missing answer actions")
            return
        }
        #expect(source == "Here is **the answer**.")
        choices.reduce(.expand(work, false))
        #expect(plan.rows(choices).map(\.id) == initial.map(\.id))
        choices.reduce(.expand(work, true))
        #expect(TranscriptPlan(chat).rows(choices).map(\.id) == all.map(\.id))
        #expect(plan.rows().count == 4)
    }

    @Test func mixedRunsRespectImagesMarkersAndExplicitGroups() throws {
        let photos = (1...48).map { ViewedImage(id: "\($0)", name: "Map \($0)", width: $0 * 20, height: 100) }
        let calls = [
            call(.command("swift test")), call(.read("Map.swift")), call(.command("swift build")),
            call(.read("Map.swift"), detail: "First 12 lines"),
            call(.images(Array(photos.prefix(24)))), call(.images(Array(photos.suffix(24)))),
            progress, call(.searchFiles("map")), call(.command("swift test")),
            Entry(.work(.compaction(.running))), call(.command("first"), group: "a"),
            call(.command("second"), group: "b"),
        ]
        var chat = Conversation(
            project: "Example", title: "Calls", entries: [Entry(.prompt("Look"))] + calls, phase: .streaming)
        let plan = TranscriptPlan(chat)
        let rows = plan.rows()
        try #require(rows.count == 9)
        #expect(rows[1].node.title == "Read 1 file, ran 2 commands")
        #expect(rows[1].node.icon == "book")
        #expect(rows[1].node.children.map(\.icon) == ["terminal", "book", "terminal", "book"])
        #expect(rows[1].node.children.map(\.id.entry) == calls.prefix(4).map(\.id))
        #expect(rows[2].node.title == "Viewed 48 images")
        #expect(rows[2].expanded == true)
        guard case .images(let strip) = rows[3].node.body else {
            Issue.record("Missing strip")
            return
        }
        #expect(strip == photos)
        #expect(rows[5].node.title == "Searched files, ran 1 command")
        #expect(rows[6].node.title == "Compacting context · This can take a few minutes")
        #expect(rows[6].expanded == nil)
        #expect(rows[7].node.title == "Ran first" && rows[8].node.title == "Ran second")
        var choices = TranscriptChoices()
        choices.reduce(.expand(rows[2].id, false))
        let updated = ToolCall(.command("swift test"), detail: "Passed")
        chat.receive(.call(updated), id: calls[0].id)
        chat.receive(.call(updated), id: calls[0].id)
        chat.receive(.compaction(.completed), id: calls[9].id)
        let refreshed = TranscriptPlan(chat).rows(choices)
        try #require(refreshed.count == 8)
        #expect(refreshed[1].id == rows[1].id && refreshed[1].node.children.count == 4)
        #expect(refreshed[2].expanded == false)
        #expect(refreshed[5].node.title == "Context compacted")
        choices.reduce(.expand(rows[1].id, true))
        choices.reduce(.expand(rows[1].node.children[0].id, true))
        let nested = TranscriptPlan(chat).rows(choices)
        #expect(nested[3].id.part == .detail && nested[3].parent == nested[2].id)
    }

    @Test func stoppedAndFailedTurnsRetainWork() {
        let notice = Entry(.status("Stopped"))
        var stopped = prompt
        stopped.turn = TurnRecord(outcome: .stopped(notice: notice.id), elapsed: 83383)
        let thread = Conversation(project: "Example", title: "Stop", entries: [stopped, progress, notice])
        let rows = TranscriptPlan(thread).rows()
        #expect(rows.compactMap(\.node.title) == ["You stopped after 23h 9m 43s"])
        #expect(rows.map(\.id.entry) == [prompt.id, notice.id, progress.id, prompt.id])
        for phase in [
            Phase.idle, .streaming, .waiting(Approval(action: "Edit", folder: "Example")),
            .failed("Lost connection"),
        ] {
            let chat = Conversation(
                project: "Example", title: "No answer", entries: [Entry(.prompt("Go")), progress], phase: phase)
            #expect(TranscriptPlan(chat).rows().map(\.id.part) == [.content, .content])
        }
        let empty = Conversation(project: "Example", title: "No work", entries: [prompt, answer])
        #expect(TranscriptPlan(empty).rows().map(\.id.part) == [.content, .content, .actions])
    }

    @Test func turnIDsSeparateIdenticalProviderIDsAndPreserveFailedAttempts() {
        let call = call(.read("Example.swift"))
        let retry = Entry(.status("Retrying"), turn: .init(outcome: .completed))
        var failed = prompt
        failed.turn?.outcome = .failed
        let thread = Conversation(
            project: "Example", title: "Retry", entries: [failed, call, answer, retry, call, answer])
        let plan = TranscriptPlan(thread)
        let rows = plan.rows()
        #expect(rows.compactMap(\.node.title) == ["Read Example.swift", "Turn failed", "Work details"])
        #expect(Set(rows.map(\.id)).count == rows.count)
        #expect(rows.filter { $0.id.part == .actions }.count == 1)
    }

    @Test func transientCompactionClearsOnResumeAndUpdatesOnlyWhenConfirmed() {
        var chat = Conversation(
            project: "Example", title: "Work", entries: [Entry(.prompt("Inspect"))], phase: .streaming)
        let id = UUID()
        chat.receive(.compaction(.running), id: id)
        chat.receive(.compaction(.running), id: id)
        #expect(TranscriptPlan(chat).rows().count == 2)
        chat.receive(.progress("Continuing"), id: UUID())
        #expect(TranscriptPlan(chat).rows().compactMap(\.node.title).isEmpty)
        chat.receive(.compaction(.completed), id: id)
        #expect(TranscriptPlan(chat).rows().compactMap(\.node.title) == ["Context compacted"])
        #expect(TranscriptPlan(chat).rows()[1].id.entry == id)
    }

    @Test func timeIsWallClockAndCompletionIsIdempotent() {
        let now = Date(timeIntervalSinceReferenceDate: 200)
        var record = TurnRecord(outcome: .running, started: now)
        record.finish(.completed, at: now.addingTimeInterval(1038))
        record.finish(.failed, at: now.addingTimeInterval(9999))
        #expect(record.outcome == .completed)
        #expect(record.elapsed.map(TurnRecord.duration) == "17m 18s")
        #expect(TurnRecord.duration(-3) == "0s")
    }
}
