import Foundation
import OpenAPIRuntime

extension MisoAPI {
    /// Follow a snapshot or the last complete group, without an implicit retry.
    public func events(after cursor: String) async throws -> Changes {
        guard Self.hasReadIDs(cursor) else { throw MisoAPI.Failure.invalidRequest }
        let body = try await Self.perform {
            try await client.events(query: .init(after: cursor)).ok.body.textEventStream
        }
        return Changes(body: body)
    }

    /// Pull one complete group at a time. An interrupted group never escapes the iterator.
    public struct Changes: AsyncSequence, Sendable {
        public typealias Element = ChangeGroup
        fileprivate let body: HTTPBody
        fileprivate static let byteLimit = 16 * 1024 * 1024
        fileprivate static let frameLimit = byteLimit + 1024

        public func makeAsyncIterator() -> AsyncIterator {
            AsyncIterator(source: body.makeAsyncIterator())
        }

        public struct AsyncIterator: AsyncIteratorProtocol {
            fileprivate var source: HTTPBody.AsyncIterator
            fileprivate var chunk: ArraySlice<UInt8> = []

            public mutating func next() async throws -> ChangeGroup? {
                var changes = [Change]()
                var cursor: String?
                var count = 0
                var bytes = 0
                do {
                    try Task.checkCancellation()
                    while let frame = try await nextFrame() {
                        try Task.checkCancellation()
                        guard !frame.name.isEmpty else { continue }
                        let data = Data(frame.data.utf8)
                        guard bytes + data.count <= Changes.byteLimit || frame.name == "reset" else {
                            throw MisoAPI.Failure.invalidResponse
                        }
                        let header = try JSONDecoder().decode(Header.self, from: data)
                        guard header.type == frame.name else { throw MisoAPI.Failure.invalidResponse }
                        if header.type == "reset" { return .reset }
                        count += 1
                        bytes += data.count
                        guard count <= 8192, let id = header.cursor,
                            MisoAPI.hasReadIDs(id), cursor?.utf8.elementsEqual(id.utf8) != false
                        else { throw MisoAPI.Failure.invalidResponse }
                        cursor = id
                        if let change = try MisoAPI.change(data, type: header.type) {
                            changes.append(change)
                        }
                        if let end = frame.id {
                            guard end.utf8.elementsEqual(id.utf8) else { throw MisoAPI.Failure.invalidResponse }
                            return .saved(cursor: id, changes: changes)
                        }
                    }
                    try Task.checkCancellation()
                    return nil
                } catch {
                    try Task.checkCancellation()
                    if error is DecodingError { throw MisoAPI.Failure.invalidResponse }
                    throw error as? MisoAPI.Failure ?? MisoAPI.Failure.transport
                }
            }

            // Each id belongs only to this frame. A transport chunk may split
            // a line, include many frames or end without a blank line.
            private mutating func nextFrame() async throws -> Frame? {
                var frame = Frame()
                var line = [UInt8]()
                var size = 0
                while true {
                    if chunk.isEmpty {
                        guard let next = try await source.next() else { return nil }
                        chunk = next
                    }
                    let end = chunk.firstIndex(of: 10) ?? chunk.endIndex
                    size += end - chunk.startIndex + (end == chunk.endIndex ? 0 : 1)
                    guard size <= Changes.frameLimit else { throw MisoAPI.Failure.invalidResponse }
                    line.append(contentsOf: chunk[..<end])
                    chunk = chunk[end...]
                    guard !chunk.isEmpty else { continue }
                    chunk.removeFirst()
                    if line.last == 13 { line.removeLast() }
                    if line.isEmpty { return frame }
                    guard let string = String(validating: line, as: UTF8.self) else {
                        throw MisoAPI.Failure.invalidResponse
                    }
                    frame.add(string)
                    line.removeAll(keepingCapacity: true)
                }
            }

            private struct Header: Decodable {
                let type: String
                let cursor: String?
            }

            private struct Frame {
                var name = ""
                var id: String?
                var data = ""

                mutating func add(_ line: String) {
                    guard let colon = line.firstIndex(of: ":") else { return }
                    var value = line[line.index(after: colon)...]
                    if value.first == " " { value = value.dropFirst() }
                    switch line[..<colon] {
                    case "event": name = String(value)
                    case "id": id = String(value)
                    case "data":
                        data += value
                        data += "\n"
                    default: break
                    }
                }
            }
        }
    }
}

/// Keep the request alive while its iterator exists and cancel an idle socket on exit.
final class EventLines: AsyncSequence, Sendable {
    private let bytes: URLSession.AsyncBytes

    init(_ bytes: URLSession.AsyncBytes) { self.bytes = bytes }
    deinit { bytes.task.cancel() }

    func makeAsyncIterator() -> Iterator { Iterator(owner: self, source: bytes.makeAsyncIterator()) }

    struct Iterator: AsyncIteratorProtocol {
        let owner: EventLines
        var source: URLSession.AsyncBytes.Iterator

        mutating func next() async throws -> ArraySlice<UInt8>? {
            let task = owner.bytes.task
            return try await withTaskCancellationHandler {
                var line: [UInt8] = []
                while let byte = try await source.next() {
                    guard line.count < MisoAPI.Changes.frameLimit else { throw MisoAPI.Failure.invalidResponse }
                    line.append(byte)
                    guard byte == 10 else { continue }
                    return line[...]
                }
                return nil
            } onCancel: {
                task.cancel()
            }
        }
    }
}
