import DependenciesTestSupport
import Foundation
import HTTPTypes
import OpenAPIRuntime
import Testing

@testable import MisoLive
@testable import MisoSDK

/// Count real HTTP requests. Dropping the first response body during text
/// delivery closes that socket while the helper continues running the turn.
private actor FeedRequests: ClientTransport {
    let base: any ClientTransport
    let interrupt: Bool
    private(set) var calls: [String] = []
    private(set) var subscriptions: [String] = []
    private var pieces = 0

    init(_ api: MisoAPI, interrupt: Bool) {
        base = api.transport
        self.interrupt = interrupt
    }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        calls.append(operationID)
        let result = try await base.send(request, body: body, baseURL: baseURL, operationID: operationID)
        guard operationID == "events", let stream = result.1 else { return result }
        subscriptions.append(try #require(request.path))
        guard interrupt, subscriptions.count == 1 else { return result }
        let bytes = stream.map { frame in
            if String(decoding: frame, as: UTF8.self).contains(#""type":"text""#) {
                try await self.receivedText()
            }
            return frame
        }
        return (result.0, HTTPBody(bytes, length: .unknown, iterationBehavior: .single))
    }

    private func receivedText() throws {
        pieces += 1
        if pieces == 3 { throw MisoAPI.Failure.transport }
    }
}

@Suite(.enabled(if: RustWorkspace.enabled), .dependencies(workspaceDependencies))
struct RustFeedTests {
    private struct Timeout: Error {}

    @Test(arguments: [false, true])
    func wholeTurnUsesOneSnapshotAndOnePage(interrupt: Bool) async throws {
        try await RustWorkspace.withWorkspace { fixture in
            let first = try await fixture.api.prepareThreadStart(
                accountID: fixture.accountID, prompt: "first", projectID: fixture.projectID
            ).send()
            _ = try await fixture.waitFor(first, status: .completed)
            let requests = FeedRequests(fixture.api, interrupt: interrupt)
            let api = MisoAPI(serverURL: fixture.session.endpoint.url, transport: requests)
            let feed = try await WorkspaceFeed(
                api: api, access: fixture.api.currentClient(), methods: fixture.api.listMethods(),
                accountID: fixture.accountID, projectID: fixture.projectID,
                ownerID: fixture.session.endpoint.deviceID)
            let updates = await feed.observe(window: UUID(), selected: first.threadID)
            let history = try await withThrowingTaskGroup(of: FeedTranscript.self) { group in
                group.addTask {
                    var turn: String?
                    var partial = false
                    for await view in updates {
                        guard let page = view.transcripts[first.threadID] else { continue }
                        if turn == nil {
                            turn = try await fixture.api.prepareTurnStart(
                                threadID: first.threadID, prompt: "stream 4096 256 60", access: .none,
                                expectedHeadTurnID: first.turnID
                            ).send().turnID
                        } else if page.thread.turnID == turn {
                            let length = page.entries.last?.replyText?.utf8.count ?? 0
                            if page.thread.status == "running", (1..<4096).contains(length) { partial = true }
                            if page.thread.status == "completed" {
                                #expect(partial && length == 4096)
                                return page
                            }
                        }
                    }
                    throw Timeout()
                }
                group.addTask {
                    try await Task.sleep(for: .seconds(25))
                    throw Timeout()
                }
                defer { group.cancelAll() }
                let firstResult = try await group.next()
                return try #require(firstResult)
            }
            await feed.close()
            let calls = await requests.calls
            #expect(calls.filter { $0 != "events" } == ["workspaceRead", "threadRead"])
            let paths = await requests.subscriptions
            #expect(paths.count == (interrupt ? 2 : 1))
            #expect(Set(paths).count == paths.count)
            let final = try await fixture.api.readTranscript(id: first.threadID)
            #expect(history.thread == final.thread && history.turns == final.turns)
            #expect(history.entries == final.entries && history.pending == final.pending)
            #expect(history.before == final.before && history.question == final.question)
        }
    }
}
