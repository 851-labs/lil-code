import Foundation
import QuartzCore
import Testing

@testable import LilCodePlayground

private final class Updates: @unchecked Sendable {
    private let lock = NSLock()
    private var storage = [ReplyRevision]()
    var values: [ReplyRevision] { lock.withLock { storage } }
    func receive(_ reply: ReplyRevision) { lock.withLock { storage.append(reply) } }
}

@Test func independentDeterministicBytesAcrossBoundaries() {
    var streams = (0..<500).map(LocalStream.init)
    #expect(Set(streams.map(\.corpus)).count == 500)
    for _ in 0..<50 {
        for i in streams.indices { streams[i].receive() }
    }
    #expect(streams.allSatisfy { $0.validate(count: 50) && !$0.validate(count: 49) })
    #expect(streams.reduce(0) { $0 + $1.bytes.count } == 1_600_000)
    #expect(Set(streams.map(\.bytes)).count == 500)
}

@Test func simultaneousLocalSourcesCatchUpAndFinishExactly() async throws {
    let log = Updates()
    let input = StreamSource(agents: 500, sink: log.receive)
    input.start(at: CACurrentMediaTime() - 0.23, until: 10)
    for _ in 0..<200 where log.values.count < 10 { try await Task.sleep(for: .milliseconds(10)) }
    let values = log.values
    let last = try #require(values.last)
    #expect(values.map(\.receipt.revision) == Array(1...10))
    #expect(values.allSatisfy { $0.source.utf8.count == $0.receipt.revision * 64 })
    let audit = input.audit(ticks: 10, rendered: last.source)
    #expect(audit.intact && audit.totalBytes == 320_000)
    #expect(!input.audit(ticks: 10, rendered: String(last.source.dropLast())).intact)
    #expect(audit.revisions.allSatisfy { $0 == 10 })
    #expect(audit.receipts.allSatisfy { $0.began <= $0.received })
}

@Test func stopResumeAndDestroyKeepTheSameLogs() async throws {
    let log = Updates()
    let input = StreamSource(agents: 5, sink: log.receive)
    input.start()
    for _ in 0..<200 where log.values.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
    await withCheckedContinuation { continuation in input.stop { continuation.resume() } }
    let stopped = log.values.count
    try await Task.sleep(for: .milliseconds(80))
    #expect(stopped > 0 && log.values.count == stopped)
    input.start(until: stopped + 2)
    for _ in 0..<200 where log.values.count < stopped + 2 { try await Task.sleep(for: .milliseconds(10)) }
    let text = try #require(log.values.last?.source)
    #expect(input.audit(ticks: stopped + 2, rendered: text).intact)
}
