import Foundation
import QuartzCore

/// Each source has its own byte sequence, append log and monotonic revision.
/// Generation is deliberately local. No file requests, child processes or sockets.
struct LocalStream {
    static let chunkSize = 64
    static let rate = 20
    static let interval = 1.0 / Double(rate)
    let id: Int
    let corpus: Data
    private(set) var bytes = Data()
    private(set) var revision = 0

    init(id: Int) {
        self.id = id
        // Rotate languages so every source is distinct, including across
        // consecutive 64-byte messages. Splits occur inside markup and code.
        let snippets = [
            ("swift", "let samples = events.filter { $0.isReady }\nlet count = samples.count + \(id)"),
            ("typescript", "const ready = rows.filter(row => row.visible)\nconst name = 'trace-\(id)'"),
            ("rust", "let visible = rows.iter().take(24);\nlet trace_id = \(id); // stable key"),
            ("python", "def collect(rows):\n    return [row for row in rows if row.visible]"),
        ]
        let headings = [
            "Index the visible rows", "Check the scroll position", "Group every update",
            "Restore the reading position",
        ]
        var source = ""
        for i in 0..<4 {
            let slot = (i + id) % snippets.count
            let (language, code) = snippets[slot]
            source += """
                ### \(headings[slot])

                Stream \(id + 1) keeps **visible text** in order while the next batch arrives.

                ~~~\(language)
                \(code)
                ~~~

                - Keep the cursor on the same line.
                - Compare the newest revision with the saved text.

                > The reader can move independently of this reply.

                """ + "\n"
        }
        corpus = Data(source.utf8)
    }

    mutating func receive() {
        let offset = bytes.count % corpus.count
        let length = min(Self.chunkSize, corpus.count - offset)
        bytes.append(corpus[offset..<(offset + length)])
        if length < Self.chunkSize { bytes.append(corpus.prefix(Self.chunkSize - length)) }
        revision += 1
    }

    func validate(count: Int) -> Bool {
        guard revision == count, bytes.count == count * Self.chunkSize else { return false }
        var expected = Data(capacity: bytes.count)
        while expected.count < bytes.count { expected.append(corpus.prefix(bytes.count - expected.count)) }
        return bytes == expected
    }
}

struct StreamReceipt: Sendable, Codable {
    let revision: Int
    let scheduled: Double
    let began: Double
    let received: Double
}

struct ReplyRevision: Sendable {
    let receipt: StreamReceipt
    let source: String
}

struct SourceAudit: Codable, Sendable {
    let agents: Int
    let totalBytes: Int
    let revisions: [Int]
    let receipts: [StreamReceipt]
    let invalidStreams: [Int]
    let expectedTicks: Int
    let foregroundExact: Bool
    var intact: Bool {
        invalidStreams.isEmpty && receipts.count == expectedTicks && foregroundExact
            && totalBytes == agents * expectedTicks * LocalStream.chunkSize
    }
}

/// One clock delivers simultaneous bursts. The serial input queue owns every
/// byte, independent of how often the presenter requests a new snapshot.
final class StreamSource: @unchecked Sendable {
    private let queue = DispatchQueue(label: "playground.sources", qos: .userInitiated)
    private var timer: DispatchSourceTimer?
    private var sources: [LocalStream] = []
    private var receipts = [StreamReceipt]()
    private let count: Int
    private let sink: @Sendable (ReplyRevision) -> Void
    private let finish: @Sendable () -> Void
    private var startTime = 0.0
    private var firstRevision = 0
    private var target = 0

    init(
        agents: Int, sink: @escaping @Sendable (ReplyRevision) -> Void, finish: @escaping @Sendable () -> Void = {}
    ) {
        precondition((1...500).contains(agents))
        count = agents
        self.sink = sink
        self.finish = finish
        queue.async { [weak self] in
            guard let self else { return }
            sources = (0..<agents).map(LocalStream.init)
        }
    }

    /// Resume existing local streams or begin a fresh set. The manual run has
    /// a finite cap so leaving the Playground open can't grow a log forever.
    func start(at time: Double? = nil, until revision: Int = 6000) {
        queue.async { [weak self] in
            guard let self, timer == nil else { return }
            guard revision > receipts.count else {
                finish()
                return
            }
            firstRevision = receipts.count
            startTime = time ?? CACurrentMediaTime()
            target = revision
            let timer = DispatchSource.makeTimerSource(queue: queue)
            self.timer = timer
            timer.setEventHandler { [weak self] in self?.tick() }
            let delay = max(0, startTime + LocalStream.interval - CACurrentMediaTime())
            timer.schedule(deadline: .now() + delay, repeating: LocalStream.interval, leeway: .microseconds(200))
            timer.resume()
        }
    }

    private func tick() {
        let now = CACurrentMediaTime()
        // Never skip a revision when the timer is coalesced. Limit a burst of
        // catch-up work so stop/cancel still reaches the input queue promptly.
        let due = Int(floor((now - startTime + 0.0005) * Double(LocalStream.rate))) + firstRevision
        let last = min(due, target, receipts.count + 8)
        while receipts.count < last {
            let began = CACurrentMediaTime()
            for i in sources.indices { sources[i].receive() }
            let revision = sources[0].revision
            let received = CACurrentMediaTime()
            let stamp = StreamReceipt(
                revision: revision,
                scheduled: startTime + Double(revision - firstRevision) * LocalStream.interval,
                began: began, received: received)
            receipts.append(stamp)
            let active = String(decoding: sources[0].bytes, as: UTF8.self)
            sink(ReplyRevision(receipt: stamp, source: active))
        }
        if receipts.count == target {
            cancelTimer()
            finish()
        }
    }

    private func cancelTimer() {
        timer?.cancel()
        timer = nil
    }

    func stop(_ completion: @escaping @Sendable () -> Void = {}) {
        queue.async { [weak self] in
            self?.cancelTimer()
            completion()
        }
    }

    /// Expensive byte-for-byte verification runs only after the measured window.
    func audit(ticks: Int, rendered: String) -> SourceAudit {
        queue.sync {
            let invalid = sources.filter { !$0.validate(count: ticks) }.map(\.id)
            return SourceAudit(
                agents: count, totalBytes: sources.reduce(0) { $0 + $1.bytes.count },
                revisions: sources.map(\.revision), receipts: receipts, invalidStreams: invalid,
                expectedTicks: ticks,
                foregroundExact: sources.first?.bytes.elementsEqual(rendered.utf8) == true)
        }
    }

    deinit { timer?.cancel() }
}
