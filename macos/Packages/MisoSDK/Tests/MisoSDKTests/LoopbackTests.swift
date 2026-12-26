import Darwin
import Foundation
import Testing

@testable import MisoSDK

struct LoopbackTests {
    typealias Failure = MisoAPI.Failure
    private let credential = "fixture-only"
    private let sse = "text/event-stream; charset=utf-8"

    @Test func requiresCanonicalLoopbackOriginAndVisibleToken() throws {
        for address in ["http://127.0.0.1:1234", "http://127.1.2.3:456/", "http://[::1]:8080/"] {
            let url = try #require(URL(string: address))
            _ = try MisoAPI(loopback: url, token: credential)
            for invalid in ["", "two words", "x\r\nheader", "café"] {
                #expect(throws: Failure.invalidRequest) { try MisoAPI(loopback: url, token: invalid) }
            }
        }
        for address in [
            "https://127.0.0.1:1234", "http://localhost:1234", "http://127.1:1234", "http://127.000.0.1:1234",
            "http://0.0.0.0:1234", "http://[::]:1234", "http://192.0.2.1:1234", "http://127.0.0.1",
            "http://127.0.0.1:0", "http://127.0.0.1:65536", "http://127.0.0.1:1?test", "http://[::1]:1#test",
            "http://user@127.0.0.1:1", "http://127.0.0.1:1@192.0.2.1:1", "http://127.0.0.1:1/path",
            "http://127.0.0.1:1//", "http://127.0.0.1:1/..",
        ] {
            let url = try #require(URL(string: address))
            #expect(throws: Failure.invalidRequest) { try MisoAPI(loopback: url, token: credential) }
        }
    }

    @Test func authenticatedSnapshotsAndExplicitRetriesKeepFullWidthsAndOriginalBytes() async throws {
        let peer = try LocalPeer()
        let api = try MisoAPI(loopback: peer.url, token: credential)
        let page = """
            {"cursor":"start","seq":9223372036854775807,"before":18446744073709551615,
            "thread":{"threadId":"server-id","turnId":"t","projectId":"p","ownerId":"o",
            "title":"Example","agent":"fixture","location":{"kind":"local"},"access":"read",
            "status":"waiting","updatedAt":18446744073709551615},"entries":[],"turns":[],"pending":[]}
            """
        async let read = peer.reply(page, headers: "Set-Cookie: test=unexpected\r\n")
        let thread = try await api.readThread(id: "server-id", before: .max)
        let request = try await read
        #expect(request.hasPrefix("POST /v1/thread.read HTTP/"))
        #expect(request.contains("Authorization: Bearer \(credential)\r\n"))
        let body = try #require(request.components(separatedBy: "\r\n\r\n").last)
        let input = try JSONDecoder().decode(Components.Schemas.ThreadReadInput.self, from: Data(body.utf8))
        #expect(input.before == .max && input.threadId == "server-id")
        #expect(thread.threadID == "server-id" && thread.sequence == Int64.max)
        #expect(thread.before == UInt64.max && thread.updatedAt == UInt64.max)

        let raw = #"{ "accountId":"a", "requestId":"same", "prompt":"café", "effort":null }"#
        let write = try api.prepareThreadStart(json: Data(raw.utf8))
        async let dropped = peer.reply(nil)
        await #expect(throws: Failure.transport) { try await write.send() }
        let first = try await dropped
        #expect(!peer.hasConnection)

        async let post = peer.reply(#"{"threadId":"issued","turnId":"turn"}"#)
        let result = try await write.send()
        let second = try await post
        #expect(result.threadID == "issued" && result.turnID == "turn")
        for sent in [first, second] {
            #expect(sent.hasPrefix("POST /v1/thread.start HTTP/"))
            let bytes = try #require(sent.components(separatedBy: "\r\n\r\n").last)
            #expect(Data(bytes.utf8) == Data(raw.utf8))
            #expect(!sent.lowercased().contains("cookie:"))
        }
    }

    @Test func rejectsRedirectsAndReflectedCredentialsAndReportsDenials() async throws {
        let peer = try LocalPeer()
        let target = try LocalPeer()
        let api = try MisoAPI(loopback: peer.url, token: credential)
        async let redirect = peer.reply(credential, status: 307, headers: "Location: \(target.url)/other\r\n")
        await #expect(throws: Failure.server(status: 307, code: nil, message: nil)) { try await api.hello() }
        _ = try await redirect
        #expect(!target.hasConnection)
        async let reflected = peer.reply(
            #"{"error":{"code":"denied","message":"fixture\u002donly"}}"#, status: 401)
        await #expect(throws: Failure.server(status: 401, code: nil, message: nil)) { try await api.hello() }
        _ = try await reflected
        async let challenged = peer.reply(
            #"{"error":{"code":"auth","message":"Token required"}}"#, status: 401,
            headers: "WWW-Authenticate: Basic realm=\"fixture\"\r\n")
        await #expect(throws: Failure.server(status: 401, code: nil, message: nil)) {
            try await api.events(after: "start")
        }
        _ = try await challenged
        #expect(!peer.hasConnection)
        async let denied = peer.reply(#"{"error":{"code":"forbidden","message":"Read required"}}"#, status: 403)
        await #expect(throws: Failure.server(status: 403, code: "forbidden", message: "Read required")) {
            try await api.events(after: "start")
        }
        _ = try await denied
        async let oversized = peer.reply(String(repeating: "x", count: 8193), status: 401)
        await #expect(throws: Failure.server(status: 401, code: nil, message: nil)) { try await api.hello() }
        _ = try await oversized
    }

    private let saved = "event: future\nid: x\ndata: {\"cursor\":\"x\",\"type\":\"future\"}\n\n"

    @Test func streamSpansChunksSkipsUnknownEventsAndResumesCompleteGroups() async throws {
        let peer = try LocalPeer()
        let api = try MisoAPI(loopback: peer.url, token: credential)
        let data =
            ": heartbeat\n\nevent: removed\r\ndata: {\"cursor\":\"x\",\"type\":\"removed\",\r\n"
            + "data: \"kind\":\"project\",\"id\":\"π\"}\r\n\r\n" + saved
            + "event: future\ndata: {\"cursor\":\"y\",\"type\":\"future\"}\n\n"
            + "event: future\nid: y\ndata: {\"cursor\":\"y\",\"type\":\"future\"}"
        async let subscription = peer.reply(data, type: sse, fragmented: true)
        var received: [MisoAPI.ChangeGroup] = []
        for try await group in try await api.events(after: "start") { received.append(group) }
        #expect(received == [.saved(cursor: "x", changes: [.removed(kind: "project", id: "π")])])
        let request = try await subscription
        #expect(request.hasPrefix("GET /v1/events?after=start HTTP/"))
        #expect(request.contains("Authorization: Bearer \(credential)\r\n"))

        async let reconnected = peer.reply("event: reset\ndata: {\"type\":\"reset\"}\n\n", type: sse)
        received.removeAll()
        for try await group in try await api.events(after: "x") { received.append(group) }
        #expect(received == [.reset])
        let fresh = try await reconnected
        #expect(fresh.hasPrefix("GET /v1/events?after=x HTTP/"))
        #expect(!fresh.lowercased().contains("last-event-id"))
    }

    @Test func frameLimitDoesNotTruncateABurstOfSmallChanges() async throws {
        let peer = try LocalPeer()
        let api = try MisoAPI(loopback: peer.url, token: credential)
        let projects = (0..<500).map { "project-\($0)" }
        let burst = projects.map {
            "event: removed\nid: \($0)\ndata: {\"cursor\":\"\($0)\",\"type\":\"removed\",\"kind\":\"project\",\"id\":\"\($0)\"}\n\n"
        }.joined()
        async let exchange = peer.reply(burst, type: sse)
        var groups: [MisoAPI.ChangeGroup] = []
        for try await group in try await api.events(after: "start") { groups.append(group) }
        #expect(groups == projects.map { .saved(cursor: $0, changes: [.removed(kind: "project", id: $0)]) })
        _ = try await exchange
    }

    @Test func malformedAndOversizedFramesFailClosed() async throws {
        let peer = try LocalPeer()
        let api = try MisoAPI(loopback: peer.url, token: credential)
        async let wrongType = peer.reply("not a stream", type: "text/html")
        await #expect(throws: Failure.invalidResponse) { try await api.events(after: "start") }
        _ = try await wrongType
        async let exchange = peer.reply("event: removed\ndata: {\n\n", type: sse)
        await #expect(throws: Failure.invalidResponse) {
            for try await _ in try await api.events(after: "start") {}
        }
        _ = try await exchange
        let partial = saved.replacingOccurrences(of: "id: x\n", with: "")
        for bytes in [
            saved.replacingOccurrences(of: "id: x", with: "id: y"),
            saved.replacingOccurrences(of: "event: future", with: "event: removed"),
            partial + saved.replacingOccurrences(of: "x", with: "y"),
            String(repeating: partial, count: 8192) + saved,
            String(repeating: "x", count: (16 << 20) + 1025),
            partial + "event: future\ndata: " + String(repeating: " ", count: 16 << 20) + "{}\n\n",
        ] {
            let client = try fixtureAPI(RecordingTransport(bytes, contentType: sse))
            await #expect(throws: Failure.invalidResponse) {
                for try await _ in try await client.events(after: "start") {}
            }
        }
    }

    @Test func droppingTheSubscriptionClosesTheSocket() async throws {
        let peer = try LocalPeer()
        let api = try MisoAPI(loopback: peer.url, token: credential)
        async let exchange = peer.reply(saved, type: sse, waitForClose: true)
        for try await hint in try await api.events(after: "start") {
            #expect(hint == .saved(cursor: "x", changes: []))
            break
        }
        _ = try await exchange
    }

    @Test func cancellingDuringAnUnfinishedReadClosesTheSocket() async throws {
        let peer = try LocalPeer()
        let api = try MisoAPI(loopback: peer.url, token: credential)
        let (progress, started) = AsyncStream<Void>.makeStream()
        async let exchange = peer.reply("{", waitForClose: true, didSend: started)
        let read = Task { try await api.hello() }
        for await _ in progress { break }
        read.cancel()
        await #expect(throws: CancellationError.self) { try await read.value }
        _ = try await exchange
    }

    @Test func cancellingWhileWaitingForTheNextEventClosesTheSocket() async throws {
        let peer = try LocalPeer()
        let api = try MisoAPI(loopback: peer.url, token: credential)
        async let request = peer.reply(saved, type: sse, waitForClose: true)
        let (stream, ready) = AsyncStream<Void>.makeStream()
        let listener = Task {
            defer { ready.finish() }
            for try await hint in try await api.events(after: "start")
            where hint == .saved(cursor: "x", changes: []) { ready.yield() }
        }
        var iterator = stream.makeAsyncIterator()
        try #require(await iterator.next() != nil)
        listener.cancel()
        await #expect(throws: CancellationError.self) { try await listener.value }
        _ = try await request
    }
}

/// One deterministic peer, exclusively on an ephemeral 127.0.0.1 socket.
/// Keep blocking socket calls off the cooperative executor.
private final class LocalPeer: Sendable {
    private enum Problem: Error { case socket, timeout, incomplete, stillOpen }
    private let listener: FileHandle
    let url: URL

    init() throws {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { throw Problem.socket }
        listener = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr = in_addr(s_addr: INADDR_LOOPBACK.bigEndian)
        var length = socklen_t(address.sin_len)
        let bound = withUnsafeMutablePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(fd, $0, length) == 0 && getsockname(fd, $0, &length) == 0
            }
        }
        guard bound, listen(fd, 4) == 0,
            let endpoint = URL(string: "http://127.0.0.1:\(UInt16(bigEndian: address.sin_port))/")
        else { throw Problem.socket }
        url = endpoint
    }

    var hasConnection: Bool { pending(timeout: 0) }

    private func pending(timeout: Int32) -> Bool {
        var ready = pollfd(fd: listener.fileDescriptor, events: Int16(POLLIN), revents: 0)
        return poll(&ready, 1, timeout) > 0
    }

    /// A nil body disconnects immediately after accepting the complete request.
    func reply(
        _ body: String?, status: Int = 200, type: String = "application/json", headers: String = "",
        fragmented: Bool = false, waitForClose: Bool = false, didSend: AsyncStream<Void>.Continuation? = nil
    ) async throws -> String {
        try await withCheckedThrowingContinuation { continuation in
            DispatchQueue.global().async { [self] in
                defer { didSend?.finish() }
                continuation.resume(
                    with: Result {
                        guard pending(timeout: 5_000) else { throw Problem.timeout }
                        let fd = accept(listener.fileDescriptor, nil, nil)
                        guard fd >= 0 else { throw Problem.socket }
                        let connection = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
                        defer { try? connection.close() }
                        var timeout = timeval(tv_sec: 5, tv_usec: 0)
                        _ = setsockopt(
                            fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout.size(ofValue: timeout)))
                        var disabled: Int32 = 1
                        _ = setsockopt(
                            fd, SOL_SOCKET, SO_NOSIGPIPE, &disabled,
                            socklen_t(MemoryLayout.size(ofValue: disabled)))
                        let request = try readRequest(fd)
                        guard let body else { return request }
                        var head =
                            "HTTP/1.1 \(status) Fixture\r\nContent-Type: \(type)\r\n\(headers)Connection: close\r\n"
                        if fragmented {
                            head += "Transfer-Encoding: chunked\r\n"
                        } else if !waitForClose {
                            head += "Content-Length: \(body.utf8.count)\r\n"
                        }
                        try connection.write(contentsOf: Data((head + "\r\n").utf8))
                        if fragmented {
                            for byte in body.utf8 {
                                try connection.write(contentsOf: Data([49, 13, 10, byte, 13, 10]))
                            }
                            try connection.write(contentsOf: Data("0\r\n\r\n".utf8))
                        } else {
                            try connection.write(contentsOf: Data(body.utf8))
                        }
                        didSend?.yield()
                        if waitForClose {
                            var byte: UInt8 = 0
                            let n = recv(fd, &byte, 1, 0)
                            guard n == 0 || (n < 0 && errno == ECONNRESET) else { throw Problem.stillOpen }
                        }
                        return request
                    })
            }
        }
    }

    private func readRequest(_ fd: Int32) throws -> String {
        var request = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while request.count < 16_384 {
            let n = recv(fd, &buffer, buffer.count, 0)
            guard n > 0 else { throw Problem.incomplete }
            request.append(contentsOf: buffer.prefix(n))
            guard let delimiter = request.range(of: Data("\r\n\r\n".utf8)) else { continue }
            let head = String(decoding: request[..<delimiter.lowerBound], as: UTF8.self)
            let length = head.lowercased().components(separatedBy: "\r\n").first {
                $0.hasPrefix("content-length:")
            }
            let count =
                length.flatMap { Int($0.dropFirst("content-length:".count).trimmingCharacters(in: .whitespaces)) }
                ?? 0
            if request.count >= delimiter.upperBound + count { return String(decoding: request, as: UTF8.self) }
        }
        throw Problem.incomplete
    }
}
