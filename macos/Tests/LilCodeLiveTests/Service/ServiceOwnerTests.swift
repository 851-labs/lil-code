import Foundation
import Testing

@testable import LilCodeLive

struct ServiceOwnerTests {
    private typealias Script = ServiceScript
    private let login = #"{"accounts":[{"accountId":"a","agent":"codex","credentialStatus":"localLogin"}]}"#
    private let receipt = #"{"threadId":"t","turnId":"u"}"#
    private let start = Data(
        #"{ "requestId":"one","projectId":"p","accountId":"a","agent":"codex","access":"read","location":{"kind":"local"},"effort":null,"prompt":"say \"yes\": now" }"#
            .utf8)
    private let followUp = Data(#"{"requestId":"two","threadId":"t","prompt":"again"}"#.utf8)
    private var snapshot: String {
        """
        {"thread":{"threadId":"t","ownerId":"\(Script.device)","projectId":"p","accountId":"a",
        "agent":"codex","access":"read","location":{"kind":"local"}}}
        """
    }

    @Test func onlySetupMethodsAndUncredentialedAccountCreationAreAllowed() async throws {
        let script = Script([.success(Script.vacant), .success(String(Script.launched)), .success("{}")])
        let service = script.service()
        _ = try await service.ensure()
        let unauthorized = [
            ("client.issue", "{}"), ("thread.start", "{}"), ("account.remove", "{}"),
            ("account.save", #"{"agent":"codex","name":"Coding","requestId":"1","credential":"test-only"}"#),
            ("account.save", #"{"agent":"codex","name":"Coding","requestId":"2","clearCredential":true}"#),
            ("account.bind", #"{"accountId":"a","connected":true,"requestId":"3","credential":"inert"}"#),
            ("agent.inspect", #"{"agent":"codex","accountId":"a","credential":"inert"}"#),
            ("account.list", #"{"credential":"inert"}"#),
            ("project.register", #"{"requestId":"4","path":"/fixture","trusted":false}"#),
        ]
        for (method, body) in unauthorized {
            await #expect(throws: ServiceFailure.denied) {
                try await service.ownerCall(method, body: Data(body.utf8), instanceID: Script.id)
            }
        }
        let creation = Data(#"{"agent":"codex","name":"On this Mac","requestId":"3"}"#.utf8)
        _ = try await service.ownerCall("account.save", body: creation, instanceID: Script.id)
        let calls = await script.calls
        try #require(calls.count == 3)
        #expect(calls[2].args.suffix(3) == ["call", "account.save", "-"])
        #expect(calls[2].body == creation && !calls[2].unlock)
    }

    @Test func localLoginRequiresTheSameAccountDeviceAndReadOnlyThreadForEveryTurn() async throws {
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)),
            .success(login), .success(receipt),
            .success(snapshot), .success(login), .success(receipt),
            .success(snapshot.replacingOccurrences(of: Script.device, with: "other")),
            .success(snapshot.replacingOccurrences(of: #""read""#, with: #""edit""#)),
            .success(snapshot), .success(login.replacingOccurrences(of: "localLogin", with: "apiKey")),
        ])
        let service = script.service()
        _ = try await service.ensure()
        _ = try await service.nativeStart(
            method: "thread.start", body: start, instanceID: Script.id, projectID: "p", accountID: "a",
            agent: "codex")
        _ = try await service.nativeStart(
            method: "turn.start", body: followUp, instanceID: Script.id, projectID: "p", accountID: "a",
            agent: "codex")
        for _ in 0..<3 {
            await #expect(throws: ServiceFailure.denied) {
                try await service.nativeStart(
                    method: "turn.start", body: followUp, instanceID: Script.id, projectID: "p", accountID: "a",
                    agent: "codex")
            }
        }
        let operations = await script.calls.filter { $0.args.first == "api" }
        try #require(operations.count == 9)
        #expect(
            operations.map { $0.args[6] } == [
                "account.list", "thread.start", "thread.read", "account.list", "turn.start",
                "thread.read", "thread.read", "thread.read", "account.list",
            ])
        #expect(operations.allSatisfy { !$0.unlock && $0.args[4] == Script.id && $0.args.last == "-" })
        #expect(operations[1].body == start && operations[4].body == followUp)
    }

    @Test func aMismatchedOrAmbiguousBodyCannotUseTheOwnerChannel() throws {
        let scope = NativeScope(projectID: "p", accountID: "a", agent: "codex")
        let input = String(decoding: start, as: UTF8.self)
        for (key, replacement) in [
            (#""p""#, #""other""#), (#""a""#, #""b""#), ("codex", "fake"),
            ("read", "edit"), ("local", "newWorktree"),
        ] {
            let body = Data(input.replacingOccurrences(of: key, with: replacement).utf8)
            #expect(throws: ServiceFailure.denied) { try scope.followUp(method: "thread.start", body: body) }
        }
        for (key, duplicate) in [
            (#""access":"read""#, #""access":"read","access":"edit""#),
            (#""kind":"local""#, #""kind":"local","\u006bind":"newWorktree""#),
        ] {
            let body = Data(input.replacingOccurrences(of: key, with: duplicate).utf8)
            #expect(throws: ServiceFailure.invalidRequest) {
                try scope.followUp(method: "thread.start", body: body)
            }
        }
    }
}
