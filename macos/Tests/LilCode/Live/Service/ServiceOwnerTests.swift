import Foundation
import Testing

@testable import LilCodeLive

struct ServiceOwnerTests {
    private typealias Script = ServiceScript
    private let login = """
        {"accounts":[{"accountId":"a","agent":"codex","provider":"openai","name":"Personal",
         "auth":"subscription","credentialStatus":"localLogin"}]}
        """
    private let receipt = #"{"threadId":"t","turnId":"u"}"#
    private let start = Data(
        #"{ "requestId":"one","projectId":"p","accountId":"a","access":"read","location":{"kind":"local"},"effort":null,"prompt":"say \"yes\": now" }"#
            .utf8)
    private let followUp = Data(
        #"{"requestId":"two","threadId":"t","prompt":"again","expectedHeadTurnId":"u","access":"none"}"#.utf8)
    private var snapshot: String {
        """
        {"thread":{"threadId":"t","ownerId":"\(Script.device)","projectId":"p","accountId":"a",
        "agent":"codex","access":"read","location":{"kind":"local"},"turnId":"u"}}
        """
    }

    @Test func onlySetupMethodsAndUncredentialedAccountCreationAreAllowed() async throws {
        let script = Script([.success(Script.vacant), .success(String(Script.launched)), .success("{}")])
        let service = script.service()
        _ = try await service.ensure()
        let unauthorized = [
            ("client.issue", "{}"), ("thread.start", "{}"), ("account.remove", "{}"),
            ("account.save", #"{"agent":"codex","name":"A","requestId":"1"}"#),
            ("account.save", #"{"agent":"codex","name":"A","requestId":"1","auth":"apiKey"}"#),
            ("account.save", #"{"agent":"codex","name":"A","requestId":"1","auth":"apiKey","credential":"x"}"#),
            (
                "account.save",
                #"{"agent":"codex","name":"A","requestId":"1","auth":"subscription","credential":"x"}"#
            ),
            (
                "account.save",
                #"{"agent":"codex","name":"A","requestId":"2","auth":"subscription","clearCredential":true}"#
            ),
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
        let creation = Data(#"{"agent":"codex","name":"Personal","requestId":"3","auth":"subscription"}"#.utf8)
        _ = try await service.ownerCall("account.save", body: creation, instanceID: Script.id)
        let calls = await script.calls
        try #require(calls.count == 3)
        #expect(calls[2].args.suffix(3) == ["call", "account.save", "-"])
        #expect(calls[2].body == creation && !calls[2].unlock)
    }

    @Test func localLoginRechecksAccountDeviceAndProjectWhenAccessChanges() async throws {
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)),
            .success(login), .success(receipt),
            .success(snapshot), .success(login), .success(receipt),
            .success(snapshot.replacingOccurrences(of: Script.device, with: "other")),
            .success(snapshot.replacingOccurrences(of: #""projectId":"p""#, with: #""projectId":"q""#)),
            .success(snapshot), .success(login.replacingOccurrences(of: "subscription", with: "apiKey")),
        ])
        let service = script.service()
        _ = try await service.ensure()
        _ = try await service.nativeStart(
            method: "thread.start", body: start, instanceID: Script.id, projectID: "p", accountID: "a",
            agent: "codex", isSubscription: true)
        _ = try await service.nativeStart(
            method: "turn.start", body: followUp, instanceID: Script.id, projectID: "p", accountID: "a",
            agent: "codex", isSubscription: true)
        for _ in 0..<3 {
            await #expect(throws: ServiceFailure.denied) {
                try await service.nativeStart(
                    method: "turn.start", body: followUp, instanceID: Script.id, projectID: "p", accountID: "a",
                    agent: "codex", isSubscription: true)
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

    @Test func accountOnlyTurnsReplayTheOriginalChoiceAfterALostReply() async throws {
        let first = Data(
            #"{"requestId":"one","accountId":"a","access":"none","location":{"kind":"local"},"prompt":"start"}"#
                .utf8)
        let current = snapshot.replacingOccurrences(of: #""projectId":"p""#, with: #""projectId":null"#)
            .replacingOccurrences(of: #""read""#, with: #""none""#)
        let next = current.replacingOccurrences(of: #""turnId":"u""#, with: #""turnId":"v""#)
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)),
            .success(login), .success(receipt),
            .success(current), .success(login), .failure(.unavailable),
            .success(next), .success(login), .success(#"{"threadId":"t","turnId":"v"}"#),
        ])
        let service = script.service()
        _ = try await service.ensure()
        _ = try await service.nativeStart(
            method: "thread.start", body: first, instanceID: Script.id, projectID: nil, accountID: "a",
            agent: "codex", isSubscription: true)
        await #expect(throws: ServiceFailure.unavailable) {
            try await service.nativeStart(
                method: "turn.start", body: followUp, instanceID: Script.id, projectID: nil, accountID: "a",
                agent: "codex", isSubscription: true)
        }
        _ = try await service.nativeStart(
            method: "turn.start", body: followUp, instanceID: Script.id, projectID: nil, accountID: "a",
            agent: "codex", isSubscription: true)
        let mutations = await script.calls.filter { $0.args.dropLast().last?.hasSuffix(".start") == true }
        #expect(mutations.map(\.body) == [first, followUp, followUp])
    }

    @Test func aKeyAccountCannotRunThroughAChangedSubscriptionBinding() async throws {
        let key = login.replacingOccurrences(of: "subscription", with: "apiKey")
            .replacingOccurrences(of: "localLogin", with: "apiKey")
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)),
            .success(key), .success(receipt), .success(snapshot), .success(login),
        ])
        let service = script.service()
        _ = try await service.ensure()
        _ = try await service.nativeStart(
            method: "thread.start", body: start, instanceID: Script.id, projectID: "p", accountID: "a",
            agent: "codex", isSubscription: false)
        await #expect(throws: ServiceFailure.denied) {
            try await service.nativeStart(
                method: "turn.start", body: followUp, instanceID: Script.id, projectID: "p", accountID: "a",
                agent: "codex", isSubscription: false)
        }
        let operations = await script.calls.filter { $0.args.first == "api" }
        #expect(operations.map { $0.args[6] } == ["account.list", "thread.start", "thread.read", "account.list"])
    }

    @Test func keySetupRequiresConversationAccessBeforeOfferingTheSheet() async throws {
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)),
            .success(#"{"deviceId":"\#(Script.device)","version":1,"capabilities":["sse"]}"#),
        ])
        let service = script.service(launch: .init(codex: URL(filePath: "/usr/bin/true"), providerNetwork: true))
        let launched = try ServiceReport.read(Data(Script.launched.utf8)).endpoint(external: false, ensuring: true)
        await #expect(throws: LocalSetupError.conversationAccessUnsupported(launched)) {
            try await service.prepareKeyAccount(for: .codex)
        }
        let operations = await script.calls.filter { $0.args.first == "api" }
        #expect(operations.map { $0.args[6] } == ["server.hello"])
    }

    @Test func aMismatchedOrAmbiguousBodyCannotUseTheOwnerChannel() throws {
        let scope = NativeScope(projectID: "p", accountID: "a", agent: "codex", isSubscription: true)
        let input = String(decoding: start, as: UTF8.self)
        for (key, replacement) in [
            (#""p""#, #""other""#), (#""a""#, #""b""#), ("local", "newWorktree"),
            (#""effort":null"#, #""agent":"codex""#), (#""effort":null"#, #""auth":"apiKey""#),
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
