import AppKit
import QuartzCore

@testable import LilCodeClient
@testable import Pixelbook

/// Use the same list and two cached foreground transcripts in both runs.
@MainActor
final class InteractionFixture: ConversationSamples {
    private let client = MockClient()
    var projects: [String] { client.projects }
    var accounts: [Account] { client.accounts }
    func branches(in project: String) -> [String] { client.branches(in: project) }
    let history: [Conversation]
    let movable = UUID()
    let section = ThreadSection(id: UUID(), name: "Side Projects")
    let inbox = ThreadSection(id: UUID(), name: "Icebox")
    private(set) var sinks: [UUID: AsyncStream<Event>.Continuation] = [:]

    init() {
        let names = client.projects
        let calls = (1...9).map {
            Entry(.work(.call(ToolCall(.searchWeb("Query \($0)"), detail: "Search \($0)"))))
        }
        let task =
            [
                Entry(.prompt("Review changes"), turn: .init(outcome: .completed, elapsed: 45)),
                Entry(.work(.progress("Checking search results."))),
            ] + calls + [Entry(.reply("Finished."))]
        history =
            (0..<500).map { index in
                var entries = [Entry]()
                if index < 2 {
                    for i in 0..<24 {
                        let question = "Check change \(i) for project \(names[index])."
                        entries.append(Entry(.prompt(question), turn: .init(outcome: .completed, elapsed: 4)))
                        entries.append(Entry(.reply("**Change \(i)** passed. See file-\(i).swift for details.")))
                    }
                }
                return Conversation(
                    project: names[index % names.count], title: "Check change \(index)", pinned: index < 2,
                    entries: entries)
            } + [Conversation(id: movable, project: names[0], title: "Review changes", entries: task)]
    }

    func run(_ turn: Turn) -> AsyncStream<Event> {
        let (stream, sink) = AsyncStream<Event>.makeStream()
        sinks[turn.threadID] = sink
        return stream
    }

    func makeModel(streaming: Bool) throws -> ConversationModel {
        let model = ConversationModel(client: self)
        model.perform(.organize(.create(section, moving: movable)))
        model.perform(.organize(.create(inbox)))
        if streaming {
            // Launch before installing views. Every delta during measurement
            // flows through the model's async sequence and event reducer.
            for thread in history.dropLast().reversed() {
                model.perform(.select(thread.id))
                model.draft.text = "Check another revision"
                model.perform(.send)
            }
            guard sinks.count == 500 else { throw ReadingError.message("Incomplete stream setup") }
        }
        model.perform(.select(history[0].id))
        return model
    }

    func start() -> Task<StreamCheck, Never> {
        let channels = history.compactMap { sinks[$0.id] }
        return Task.detached(priority: .userInitiated) {
            guard !channels.isEmpty else { return StreamCheck() }
            var source = channels.indices.map { LocalStream(id: $0) }
            let start = CACurrentMediaTime()
            var ticks = 0
            var lag = [Double]()
            while !Task.isCancelled {
                let next = start + Double(ticks + 1) * LocalStream.interval
                let delay = next - CACurrentMediaTime()
                if delay > 0 { try? await Task.sleep(for: .seconds(delay)) }
                if Task.isCancelled { break }
                for i in channels.indices {
                    source[i].receive()
                    let chunk = String(decoding: source[i].bytes.suffix(LocalStream.chunkSize), as: UTF8.self)
                    channels[i].yield(.delta(chunk))
                }
                lag.append((CACurrentMediaTime() - next) * 1_000)
                ticks += 1
            }
            return StreamCheck(
                ticks: ticks, lag: lag, data: source.map(\.bytes),
                intact: source.allSatisfy { $0.validate(count: ticks) })
        }
    }

    func verify(_ run: StreamCheck, model: ConversationModel) async throws {
        guard !sinks.isEmpty else { return }
        guard run.ticks > 0, run.intact, run.data.count == sinks.count else {
            throw ReadingError.message("Invalid producer trace")
        }
        let deadline = CACurrentMediaTime() + 3
        let indexes = Dictionary(
            uniqueKeysWithValues: model.threads.enumerated().map { ($0.element.id, $0.offset) })
        for (i, data) in run.data.enumerated() {
            guard let position = indexes[history[i].id] else { throw ReadingError.message("Stream missing") }
            while true {
                if case .reply(let text) = model.threads[position].entries.last?.block,
                    text.utf8.elementsEqual(data)
                {
                    break
                }
                guard CACurrentMediaTime() < deadline else { throw ReadingError.message("Lost stream \(i)") }
                try await Task.sleep(for: .milliseconds(2))
            }
        }
    }

    func stop() {
        for channel in sinks.values { channel.finish() }
    }
}

struct StreamCheck: Sendable {
    var ticks = 0
    var lag: [Double] = []
    var data: [Data] = []
    var intact = true
}
