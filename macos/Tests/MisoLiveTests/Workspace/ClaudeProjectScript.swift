import Foundation
import HTTPTypes
import MisoSDK
import OpenAPIRuntime
import Testing

@testable import MisoLive

/// An in-memory protocol peer. It never starts a process, opens a socket or
/// simulates passing the macOS signature check. Only the typed SDK and
/// owner-channel requests from the live Swift window drive this script.
actor ClaudeProjectScript: ClientTransport {
    private enum Step: Int { case idle, decline, edit, command, completed }
    private var step = Step.idle
    private let reads = FeedFixture([], scopes: ["read", "run", "approve"])
    private let owner = ServiceScript.device
    private(set) var decisions: [String] = []
    private var binding = "localLogin"

    func changeBinding() { binding = "apiKey" }

    func workspace(root: URL) async throws -> WorkspaceAccess {
        let helper = ServiceHelper { args, input in try await self.call(args, input) }
        let profile = ServiceProfile(url: root.appending(path: "profile"), store: MemoryServiceCredentials())
        let service = LocalService(helper: helper, target: .profile(profile))
        let endpoint = try await service.ensure()
        let api = MisoAPI(serverURL: endpoint.url, transport: self)
        let session = ServiceSession(endpoint: endpoint, token: "fixture", clientID: "c")
        let scope = DraftScope(deviceID: owner, clientID: "c", projectID: "p", accountID: "a")
        return try await WorkspaceAccess(
            service: service, session: session, scope: scope, api: api, grant: api.currentClient(),
            methods: api.listMethods(), agent: "claude", project: "Sample", account: "Claude Code",
            isSubscription: true, projectURL: URL(filePath: "/project"), verifiedProject: nil)
    }

    private func call(_ args: [String], _ input: Data) async throws -> Data {
        switch args.first {
        case "discover": return Data(ServiceScript.vacant.utf8)
        case "ensure": return Data(ServiceScript.launched.utf8)
        case "api":
            try #require(args.count == 8 && args[4] == ServiceScript.id && args.last == "-")
        default: throw ServiceFailure.denied
        }
        let start = try #require(input.firstIndex(of: 10))
        let request = try #require(
            JSONSerialization.jsonObject(with: input.suffix(from: start + 1)) as? [String: Any])
        switch args[6] {
        case "account.list":
            try #require(request.isEmpty)
            let account = """
                {"accountId":"a","agent":"claude","name":"Claude Code","provider":"anthropic",
                 "auth":"subscription","credentialStatus":"\(binding)"}
                """
            return Data(#"{"accounts":[\#(account)]}"#.utf8)
        case "thread.start":
            try #require(step == .idle && (request["requestId"] as? String)?.isEmpty == false)
            try #require(
                Set(request.keys) == ["requestId", "accountId", "projectId", "prompt", "location", "access"])
            try #require(request["accountId"] as? String == "a" && request["projectId"] as? String == "p")
            try #require(request["access"] as? String == "edit")
            try #require(request["location"] as? [String: String] == ["kind": "local"])
            try #require(request["prompt"] as? String == "Review the notes")
            step = .decline
            await publish()
            return Data(#"{"threadId":"t","turnId":"u"}"#.utf8)
        case "approval.respond":
            let decision = try #require(request["decision"] as? String)
            try #require(Set(request.keys) == ["threadId", "turnId", "approvalId", "decision", "requestId"])
            try #require(request["threadId"] as? String == "t" && request["turnId"] as? String == "u")
            try #require(request["approvalId"] as? String == "approval-\(step.rawValue)")
            switch (step, decision) {
            case (.decline, "deny"): step = .edit
            case (.edit, "allowOnce"): step = .command
            case (.command, "allowOnce"): step = .completed
            default: throw ServiceFailure.denied
            }
            decisions.append(decision)
            await publish()
            return Data(#"{"ok":true}"#.utf8)
        default: throw ServiceFailure.denied
        }
    }

    private var status: String { step == .completed ? "completed" : "waiting" }
    private var thread: String {
        """
        {"threadId":"t","ownerId":"\(owner)","projectId":"p","title":"Review notes","turnId":"u",
         "status":"\(status)","accountId":"a","agent":"claude","path":"/project",
         "location":{"kind":"local"},"access":"edit","updatedAt":\(step.rawValue)}
        """
    }

    private var pending: String {
        let action: String
        switch step {
        case .idle, .completed: return ""
        case .decline:
            action = """
                {"kind":"fileChange","cwd":"/project","changes":[
                    {"type":"diff","path":"denied.txt","oldText":null,"newText":"decline me"}]}
                """
        case .edit:
            action = """
                {"kind":"fileChange","cwd":"/project","changes":[
                    {"type":"diff","path":"notes.txt","oldText":"draft","newText":"reviewed"}]}
                """
        case .command:
            action = """
                {"kind":"command","cwd":"/project","command":"cat notes.txt","isolatedCopy":true,"network":false}
                """
        }
        return """
            {"threadId":"t","turnId":"u","approvalId":"approval-\(step.rawValue)","agent":"claude",
             "cwd":"/project","scope":"once","choices":["allowOnce","deny"],"expiresAt":4102444800000,
             "action":\(action)}
            """
    }

    private func publish() async {
        let ids = #""threadId":"t","ownerId":"\#(owner)","turnId":"u""#
        let answer = step == .completed ? "Review complete" : "Reviewing"
        await reads.commit([
            ("thread", "\"thread\":\(thread)"),
            ("turn", #""turn":{\#(ids),"startedAt":1,"number":1,"access":"edit","status":"\#(status)"}"#),
            (
                "entry",
                #""entry":{\#(ids),"entryId":"answer","position":1,"kind":"message","role":"assistant","text":"\#(answer)"}"#
            ),
            ("approval", ids + ",\"approval\":\(pending.isEmpty ? "null" : pending)"),
        ])
    }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (
        HTTPResponse, HTTPBody?
    ) {
        let json: String
        switch operationID {
        case "serverHello":
            json = """
                {"version":1,"deviceId":"\(owner)","capabilities":["sse","conversationAccess"],"maxRequestBytes":1048576}
                """
        case "apiList":
            let methods = [
                ("workspace.read", "read"), ("thread.read", "read"), ("project.list", "read"),
                ("thread.start", "run"), ("turn.start", "run"), ("turn.cancel", "run"),
                ("approval.respond", "approve"),
            ].map { name, grant in
                #"{"name":"\#(name)","grant":"\#(grant)","mutation":\#(grant != "read"),"summary":"fixture"}"#
            }
            json = #"{"methods":[\#(methods.joined(separator: ","))]}"#
        case "workspaceRead":
            json = """
                {"cursor":"c\(step.rawValue)","agents":[],"accounts":[],"threads":[\(step == .idle ? "" : thread)],
                 "projects":[{"projectId":"p","name":"Sample","trusted":true,"path":"/project"}]}
                """
        case "threadRead":
            let ids = #""threadId":"t","ownerId":"\#(owner)","turnId":"u""#
            let answer = step == .completed ? "Review complete" : "Reviewing"
            json = """
                {"cursor":"c\(step.rawValue)","seq":\(step.rawValue),"thread":\(thread),"pending":[\(pending)],
                 "turns":[{\(ids),"startedAt":1,"number":1,"access":"edit","status":"\(status)"}],
                 "entries":[{\(ids),"entryId":"answer","position":1,"kind":"message","role":"assistant","text":"\(answer)"}]}
                """
        case "events", "projectList", "clientCurrent":
            return try await reads.send(request, body: body, baseURL: baseURL, operationID: operationID)
        default:
            Issue.record("Unexpected scoped request \(operationID)")
            throw MisoAPI.Failure.invalidRequest
        }
        return (HTTPResponse(status: .ok, headerFields: [.contentType: "application/json"]), HTTPBody(json))
    }
}
