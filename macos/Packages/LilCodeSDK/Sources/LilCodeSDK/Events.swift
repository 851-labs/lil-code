import Foundation
import OpenAPIRuntime

extension LilCodeAPI {
    /// V1 invalidations carry no cursor. Refresh all authorized snapshots on
    /// ready (also after reconnect) or when a changed hint omits its project.
    public enum Event: Sendable, Equatable {
        case ready
        case changed(projectID: String?)
    }

    /// Reads on demand, without a producer task or a queue of stale hints.
    /// The caller owns reconnect and coalescing of snapshot fetches.
    public struct Events: AsyncSequence, Sendable {
        public typealias Element = Event
        fileprivate let body: HTTPBody

        public func makeAsyncIterator() -> AsyncIterator {
            AsyncIterator(source: body.asDecodedServerSentEvents(while: { _ in true }).makeAsyncIterator())
        }

        public struct AsyncIterator: AsyncIteratorProtocol {
            fileprivate var source:
                ServerSentEventsDeserializationSequence<
                    ServerSentEventsLineDeserializationSequence<HTTPBody>
                >.AsyncIterator

            public mutating func next() async throws -> Event? {
                do {
                    try Task.checkCancellation()
                    while let event = try await source.next() {
                        try Task.checkCancellation()
                        switch event.event {
                        case "ready": return .ready
                        case "changed":
                            guard let data = event.data,
                                let hint = try? JSONDecoder().decode(
                                    Components.Schemas.Refresh.self, from: Data(data.utf8))
                            else { throw LilCodeAPI.Failure.invalidResponse }
                            return .changed(projectID: hint.projectId)
                        default: continue
                        }
                    }
                    try Task.checkCancellation()
                    return nil
                } catch {
                    try Task.checkCancellation()
                    throw error as? LilCodeAPI.Failure ?? LilCodeAPI.Failure.transport
                }
            }
        }
    }

    /// Subscribe before reading snapshots. EOF ends this subscription.
    public func events() async throws -> Events {
        let body = try await Self.perform { try await client.events().ok.body.textEventStream }
        return Events(body: body)
    }
}

/// Limit each untrusted frame before handing it to the OpenAPI SSE decoder.
/// The iterator holds the request alive, including when the sequence is temporary.
final class EventFrames: AsyncSequence, Sendable {
    private let bytes: URLSession.AsyncBytes

    init(_ bytes: URLSession.AsyncBytes) { self.bytes = bytes }
    deinit { bytes.task.cancel() }

    func makeAsyncIterator() -> Iterator { Iterator(owner: self, source: bytes.makeAsyncIterator()) }

    struct Iterator: AsyncIteratorProtocol {
        let owner: EventFrames
        var source: URLSession.AsyncBytes.Iterator

        mutating func next() async throws -> ArraySlice<UInt8>? {
            let task = owner.bytes.task
            return try await withTaskCancellationHandler {
                var frame: [UInt8] = []
                var lineStart = 0
                while let byte = try await source.next() {
                    guard frame.count < 16 * 1024 else { throw LilCodeAPI.Failure.invalidResponse }
                    frame.append(byte)
                    guard byte == 10 else { continue }
                    let width = frame.count - lineStart
                    if width == 1 || (width == 2 && frame[lineStart] == 13) {
                        guard String(validating: frame, as: UTF8.self) != nil else {
                            throw LilCodeAPI.Failure.invalidResponse
                        }
                        return frame[...]
                    }
                    lineStart = frame.count
                }
                return nil
            } onCancel: {
                task.cancel()
            }
        }
    }
}
