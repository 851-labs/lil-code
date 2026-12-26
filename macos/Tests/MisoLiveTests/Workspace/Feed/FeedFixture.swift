import Foundation
import HTTPTypes
import MisoLive
import MisoSDK
import OpenAPIRuntime
import Testing

/// Exercise the SDK's real requests, JSON decoding and SSE iterator in memory.
actor FeedFixture: ClientTransport {
    struct Row: Sendable {
        var id = "visible"
        var title = "Original"
        var owner = "owner"
        var account: String? = "a"
        var project: String? = "p"
        var access = "read"
        var path: String?
        var worktree = false
        var status = "completed"
        var turns: [UInt64] = [2]
        var older: [UInt64] = [1]
        var cursor: UInt64?
        var sequence: Int64 = 1

        var fields: String { #""threadId":"\#(id)","ownerId":"\#(owner)""# }
        var location: String {
            worktree ? #"{"kind":"newWorktree","base":"main"}"# : #"{"kind":"local"}"#
        }
        var record: String {
            """
            {\(fields),"projectId":\(jsonID(project)),"title":"\(title)","turnId":"u\(turns.last!)","status":"\(status)",
            "accountId":\(jsonID(account)),"agent":"fixture","location":\(location),
            "path":\(jsonID(path)),"access":"\(access)","updatedAt":1}
            """
        }

        func transcript(before: UInt64?) -> String {
            let numbers = before == nil ? turns : older
            let next = before == nil ? cursor.map(String.init) ?? "null" : "null"
            let turns = numbers.map {
                #"{\#(fields),"turnId":"u\#($0)","startedAt":1,"number":\#($0),"access":"\#(access)","status":"\#(status)"}"#
            }.joined(separator: ",")
            let entries = numbers.map {
                """
                {\(fields),"turnId":"u\($0)","entryId":"item\($0)","position":1,"kind":"message","role":"assistant","text":"\(title)"}
                """
            }.joined(separator: ",")
            let approval = """
                {"threadId":"\(id)","turnId":"u\(self.turns.last!)","approvalId":"pending","agent":"fixture",
                "action":{"kind":"command","command":"example"},"cwd":"project","scope":"once",
                "choices":["allow","deny"],"expiresAt":1234}
                """
            return """
                {"seq":\(sequence),"thread":\(record),"turns":[\(turns)],"entries":[\(entries)],
                "before":\(next),"pending":[\(status == "waiting" ? approval : "")]}
                """
        }
    }

    private struct Input: Decodable {
        var threadId: String?
        var turnId: String?
        var before: UInt64?
        var projectId: String?
    }

    private var channel: AsyncStream<ArraySlice<UInt8>>.Continuation?
    private var rows: [Row]
    private let account: String?
    private let project: String?
    private let scopes: [String]
    private let omitted: Set<String>
    private let manualReady: Bool
    private var failures: [String: Int] = [:]
    private var trusted = true
    private var readOverride: Row?
    private var suspendRead = false
    private var gate: CheckedContinuation<Void, Never>?
    private(set) var subscriptions = 0
    private(set) var ended = 0
    private(set) var frames = 0
    private(set) var listCount = 0
    private(set) var projectCount = 0
    private(set) var branchCount = 0
    private(set) var reads: [String] = []
    private(set) var cursors: [UInt64] = []
    private(set) var reviews: [String] = []
    private(set) var cancelledReads = 0
    var isPaused: Bool { gate != nil }

    init(
        _ rows: [Row] = [Row()], scopes: [String] = ["read", "git"], omitted: Set<String> = [],
        manualReady: Bool = false, account: String? = "a", project: String? = "p"
    ) {
        self.rows = rows
        self.account = account
        self.project = project
        self.scopes = scopes
        self.omitted = omitted
        self.manualReady = manualReady
    }

    func feed(accountID: String = "a", projectID: String? = "p") async throws -> WorkspaceFeed {
        let url = try #require(URL(string: "https://example.invalid"))
        let api = MisoAPI(serverURL: url, transport: self)
        return try await WorkspaceFeed(
            api: api, access: api.currentClient(), methods: api.listMethods(),
            accountID: accountID, projectID: projectID, ownerID: "owner")
    }

    func replace(_ rows: [Row]) { self.rows = rows }
    func overrideRead(with row: Row?) { readOverride = row }
    func revokeTrust() { trusted = false }
    func pause() { suspendRead = true }
    func resume() {
        gate?.resume()
        gate = nil
    }
    func fail(_ operation: String, status: Int) { failures[operation] = status }
    func ready() { emit("event: ready\ndata: {}\n\n") }
    func change(_ project: String? = "p") {
        let hint = project.map { #"{ "projectId": "\#($0)" }"# } ?? "{}"
        emit("event: changed\ndata: \(hint)\n\n")
    }
    func disconnect() { channel?.finish() }

    func burst(_ count: Int) {
        for index in 0..<count {
            let row = index % rows.count
            rows[row].title = "Changed \(index)"
            rows[row].sequence += 1
            change()
        }
        rows[0].title = "Last visible update"
        rows[0].sequence += 1
        change()
        // When the iterator asks for this final frame all burst hints have
        // already passed through the feed, even on a slow test machine.
        change("outside")
    }

    private func emit(_ frame: String) { channel?.yield(Array(frame.utf8)[...]) }
    private func pulled() { frames += 1 }
    private func finished() { ended += 1 }
    private func cancelled() { cancelledReads += 1 }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        if let status = failures.removeValue(forKey: operationID) {
            return (HTTPResponse(status: .init(code: status)), nil)
        }
        if operationID == "events" {
            subscriptions += 1
            let (stream, output) = AsyncStream<ArraySlice<UInt8>>.makeStream()
            channel = output
            output.onTermination = { [weak self] _ in Task { await self?.finished() } }
            if !manualReady { ready() }
            let bytes = stream.map { [weak self] frame in
                await self?.pulled()
                return frame
            }
            return (
                HTTPResponse(status: .ok, headerFields: [.contentType: "text/event-stream"]),
                HTTPBody(bytes, length: .unknown, iterationBehavior: .single)
            )
        }

        let data = try await Data(collecting: #require(body), upTo: 2048)
        let input = try JSONDecoder().decode(Input.self, from: data)
        let json: String
        switch operationID {
        case "clientCurrent":
            let scopes = scopes.map { "\"" + $0 + "\"" }.joined(separator: ",")
            json = """
                {"clientId":"c","projectId":\(jsonID(project)),"accountId":\(jsonID(account)),"scopes":[\(scopes)]}
                """
        case "apiList":
            let names = ["project.list", "thread.list", "thread.read", "changes.diff", "git.branch.list"]
            let entries = names.filter { !omitted.contains($0) }.map { name in
                let grant = name == "git.branch.list" ? "git" : "read"
                return #"{"name":"\#(name)","grant":"\#(grant)","mutation":false,"summary":"fixture"}"#
            }
            json = #"{"methods":[\#(entries.joined(separator: ","))]}"#
        case "projectList":
            projectCount += 1
            json = """
                {"projects":[{"projectId":"p","name":"Sample","path":"/project","trusted":\(trusted)},
                {"projectId":"outside","name":"Other","path":"elsewhere","trusted":true}]}
                """
        case "threadList":
            #expect(input.projectId == project)
            listCount += 1
            json = #"{"threads":[\#(rows.map(\.record).joined(separator: ","))]}"#
        case "gitBranchList":
            #expect(input.projectId == "p")
            branchCount += 1
            json = #"{"branch":"main","head":"abc","branches":[{"name":"main","head":"abc"}]}"#
        case "threadRead":
            let row = try #require(rows.first { $0.id == input.threadId })
            reads.append(row.id)
            if let cursor = input.before { cursors.append(cursor) }
            json = (readOverride ?? row).transcript(before: input.before)
            if suspendRead {
                suspendRead = false
                // Intentionally return a success even after cancellation.
                await withTaskCancellationHandler {
                    await withCheckedContinuation { gate = $0 }
                } onCancel: {
                    Task { await self.cancelled() }
                }
            }
        case "changesDiff":
            let id = try #require(input.threadId)
            let turn = try #require(input.turnId)
            reviews.append(id)
            json = """
                {"threadId":"\(id)","turnId":"\(turn)","ownerId":"owner","files":[],"preexisting":[],"available":true}
                """
        default:
            Issue.record("Unexpected operation \(operationID)")
            throw MisoAPI.Failure.invalidRequest
        }
        return (HTTPResponse(status: .ok, headerFields: [.contentType: "application/json"]), HTTPBody(json))
    }
}

private func jsonID(_ value: String?) -> String {
    value.map { #""\#($0)""# } ?? "null"
}
