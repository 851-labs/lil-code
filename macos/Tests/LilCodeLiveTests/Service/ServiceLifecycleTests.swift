import Foundation
import Synchronization
import Testing

@testable import LilCodeLive

/// A controller script records argument boundaries independently of stdin.
/// Discard control secrets after checking their format and placement.
actor ServiceScript {
    static let id = "e1cc5e59-f5fb-4245-8739-efde75beebba"
    static let device = String(repeating: "a", count: 64)
    static let vacant = #"{"state":"vacant"}"#
    static let ready = """
        {"state":"ready","version":1,"url":"http://127.0.0.1:5531","deviceId":"\(device)","instanceId":"\(id)"}
        """
    static let launched = ready.dropLast() + #","started":true}"#
    static let reused = ready.dropLast() + #","started":false}"#

    struct Call {
        let args: [String]
        let unlock: Bool
        let body: Data
    }

    private var replies: [Result<String, ServiceFailure>]
    private(set) var calls = [Call]()

    init(_ replies: [Result<String, ServiceFailure>]) { self.replies = replies }

    nonisolated var helper: ServiceHelper {
        ServiceHelper { args, input in try await self.next(args, input: input) }
    }

    nonisolated func service(
        credentials: any ServiceCredentialsStore = MemoryServiceCredentials(), launch: ServiceLaunch = .init()
    ) -> LocalService {
        let profile = ServiceProfile(
            url: URL.temporaryDirectory.appending(path: UUID().uuidString), store: credentials)
        return LocalService(helper: helper, target: .profile(profile), launch: launch)
    }

    private func next(_ args: [String], input: Data) throws -> Data {
        var unlock = false
        var body = Data()
        if args.first != "discover" {
            let line = try #require(input.firstIndex(of: 0x0a))
            let auth = try JSONDecoder().decode(ServiceProfile.Credentials.self, from: input.prefix(upTo: line))
            let secrets = [auth.controlKey, auth.passphrase].compactMap { $0 }
            let privateArguments = secrets.allSatisfy { secret in !args.contains(where: { $0.contains(secret) }) }
            #expect(privateArguments)
            let valid =
                secrets.allSatisfy { $0.utf8.count == 43 && !$0.contains("=") }
                && Set(secrets).count == secrets.count
            #expect(valid)
            unlock = auth.passphrase != nil
            body = Data(input.dropFirst(line + 1))
        } else {
            #expect(input.isEmpty)
        }
        calls.append(Call(args: args, unlock: unlock, body: body))
        guard !replies.isEmpty else {
            Issue.record("Unexpected controller call")
            throw ServiceFailure.unavailable
        }
        return try Data(replies.removeFirst().get().utf8)
    }
}

struct ServiceLifecycleTests {
    private typealias Script = ServiceScript
    private typealias Failure = ServiceFailure

    @Test func fixtureWaitsOnlyForTheLaunchLockAfterStop() async throws {
        let held = #"{"state":"starting"}"#
        let exiting = Script([.success(held), .success(Script.vacant)])
        #expect(try await ProviderFixture.waitForVacancy(exiting.service(), until: .now + .seconds(2)))
        #expect(await exiting.calls.compactMap { $0.args.first } == ["discover", "discover"])

        let timedOut = Script([.success(held)])
        #expect(try await ProviderFixture.waitForVacancy(timedOut.service(), until: .now) == false)
        let occupied = Script([.success(#"{"state":"occupied"}"#)])
        #expect(try await ProviderFixture.waitForVacancy(occupied.service(), until: .now + .seconds(2)) == false)
    }

    @Test func uncertainStartRediscoversBeforeReuseAndSecretsStayOnStdin() async throws {
        let script = Script([
            .success(Script.vacant), .failure(.unavailable), .success(Script.ready),
            .success(String(Script.reused)), .success(Script.ready),
        ])
        let tool = URL.temporaryDirectory.appending(path: "test tool")
        let service = script.service(launch: .init(codex: tool, providerNetwork: true))
        await #expect(throws: Failure.unavailable) { try await service.ensure() }
        let ready = try await service.ensure()
        #expect(ready.instanceID == Script.id && !ready.started)
        // The first launch result was lost. An authenticated attach alone
        // cannot authorize replacing this running host during an update.
        await #expect(throws: Failure.denied) { try await service.stop(instanceID: Script.id) }
        let calls = await script.calls
        try #require(calls.count == 5)
        #expect(
            calls.compactMap { $0.args.first } == [
                "discover", "ensure", "discover", "ensure", "discover",
            ])
        #expect(calls.filter(\.unlock).count == 1)
        #expect(calls[1].unlock)
        #expect(calls[1].args.suffix(3) == ["--codex", tool.path, "--provider-network"])
        #expect(calls[3].args == calls[1].args)
    }

    @Test func savedLaunchOwnershipSurvivesRelaunchAndBusyStopDefersInstallation() async throws {
        let profile = ServiceProfile(
            url: URL.temporaryDirectory.appending(path: UUID().uuidString), store: MemoryServiceCredentials())
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)),
            .success(Script.ready), .success(String(Script.reused)),
            .success(Script.ready), .failure(.busy), .success(Script.ready), .success(#"{"state":"stopped"}"#),
        ])
        _ = try await LocalService(helper: script.helper, target: .profile(profile)).ensure()
        let service = LocalService(helper: script.helper, target: .profile(profile))
        let attached = try await service.ensure()
        #expect(!attached.started)
        await #expect(throws: Failure.busy) { try await service.stop(instanceID: Script.id) }
        try await service.stop(instanceID: Script.id)
        let stops = await script.calls.filter { $0.args.first == "stop" }
        #expect(stops.count == 2)
        #expect(stops.allSatisfy { !$0.unlock && $0.args.suffix(2) == ["--instance", Script.id] })
    }

    @Test func unexpectedDiscoveryCannotStartOrStopAnything() async throws {
        let failures: [(String, Failure)] = [
            (#"{"state":"occupied"}"#, .occupied),
            (#"{"state":"unknown"}"#, .invalidResponse),
            (#"{"state":"starting"}"#, .credentials),
            (#"{"state":"stale"}"#, .credentials),
            (Script.ready, .credentials),
            (Script.ready.replacingOccurrences(of: #""version":1"#, with: #""version":2"#), .incompatible),
            (Script.ready.replacingOccurrences(of: "127.0.0.1", with: "example.org"), .invalidResponse),
            (Script.ready.replacingOccurrences(of: Script.id, with: "not-an-instance"), .invalidResponse),
        ]
        for (report, failure) in failures {
            let script = Script([.success(report)])
            let service = script.service()
            await #expect(throws: failure) { try await service.ensure() }
            await #expect(throws: Failure.denied) { try await service.stop(instanceID: Script.id) }
            #expect(await script.calls.count == 1)
        }
    }

    @Test func deviceAndInstanceCannotChangeWhileAttachingOrStopping() async throws {
        let other = Script.ready.replacingOccurrences(of: Script.id, with: UUID().uuidString.lowercased())
        let switched = Script.ready.replacingOccurrences(
            of: Script.device, with: String(repeating: "b", count: 64))
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)),
            .success(switched), .success(other), .success(Script.ready),
            .success(String(other.dropLast()) + #","started":false}"#),
        ])
        let service = script.service()
        _ = try await service.ensure()
        await #expect(throws: Failure.changed) { try await service.ensure() }
        await #expect(throws: Failure.changed) { try await service.stop(instanceID: Script.id) }
        await #expect(throws: Failure.changed) { try await service.ensure() }
        let calls = await script.calls
        #expect(calls.allSatisfy { $0.args.first != "stop" && $0.args.first != "api" })
    }

    @Test func grantRetryKeepsThePayloadAndCachesOnlyItsOwnClient() async throws {
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)), .failure(.unavailable),
            .success(Script.ready), .success(String(Script.reused)),
            .success(#"{"clientId":"reader","token":"fixture-token"}"#),
            .success(Script.ready), .success(String(Script.reused)),
            .success(Script.ready), .success(String(Script.reused)),
            .success(#"{"clientId":"owner","token":"unexpected"}"#),
        ])
        let service = script.service()
        await #expect(throws: Failure.unavailable) {
            try await service.session(projectID: "p", accountID: "a", scopes: ["run", "read"])
        }
        let result = try await service.session(projectID: "p", accountID: "a", scopes: ["read", "run"])
        let cached = try await service.session(projectID: "p", accountID: "a", scopes: ["run", "read"])
        #expect(result.clientID == "reader" && cached.clientID == result.clientID)
        #expect(!String(reflecting: cached).contains("fixture-token"))
        await #expect(throws: Failure.invalidResponse) {
            try await service.session(projectID: "p", accountID: "b", scopes: ["read", "run"])
        }
        let issues = await script.calls.filter { $0.args.first == "api" }
        try #require(issues.count == 3)
        #expect(issues[0].body == issues[1].body && issues[0].body != issues[2].body)
        #expect(issues.allSatisfy { $0.args.suffix(3) == ["call", "client.issue", "-"] && !$0.unlock })
    }

    @Test func extraScopeOrBroaderControlCannotSlipIntoAClientGrant() throws {
        let organizer = try ServiceGrant(projectID: nil, accountID: nil, scopes: ["organize", "read"])
        #expect(organizer.scopes == ["organize", "read"])
        for scopes in [["organize"], ["read", "organize", "run"], ["read", "organize", "approve"]] {
            #expect(throws: Failure.invalidRequest) {
                try ServiceGrant(projectID: nil, accountID: nil, scopes: scopes)
            }
        }
        for scopes in [["admin"], ["read", "terminal"], ["read", "future"], ["run"], []] {
            #expect(throws: Failure.invalidRequest) {
                try ServiceGrant(projectID: "p", accountID: nil, scopes: scopes)
            }
        }
        #expect(throws: Failure.invalidRequest) {
            try ServiceGrant(projectID: nil, accountID: nil, scopes: ["read", "run"])
        }
        #expect(throws: Failure.invalidRequest) {
            try ServiceGrant(projectID: "p", accountID: "a", scopes: ["read"])
        }
        let grant = try ServiceGrant(projectID: "p", accountID: "a", scopes: ["run", "approve", "read"])
        let same = try ServiceGrant(projectID: "p", accountID: "a", scopes: ["approve", "read", "run"])
        let different = try ServiceGrant(projectID: "p", accountID: "b", scopes: ["approve", "read", "run"])
        let first = try grant.body(deviceID: Script.device)
        #expect(try first == same.body(deviceID: Script.device))
        #expect(try first != different.body(deviceID: Script.device))
        #expect(try first != same.body(deviceID: "other"))
    }

    @Test func accountOnlyGrantsAreDistinctFromProjectGrantsAndCannotApprove() throws {
        let grant = try ServiceGrant(projectID: nil, accountID: "a", scopes: ["read", "run"])
        let request = try grant.body(deviceID: Script.device)
        let body = try #require(try JSONSerialization.jsonObject(with: request) as? [String: Any])
        #expect(Set(body.keys) == ["requestId", "accountId", "scopes"])
        #expect(body["accountId"] as? String == "a")
        #expect(body["scopes"] as? [String] == ["read", "run"])
        for (project, account) in [("p", "a"), (nil, "b")] {
            let other = try ServiceGrant(projectID: project, accountID: account, scopes: ["read", "run"])
            #expect(try request != other.body(deviceID: Script.device))
        }
        for permissions in [["read"], ["read", "approve"], ["read", "run", "approve"]] {
            #expect(throws: Failure.invalidRequest) {
                try ServiceGrant(projectID: nil, accountID: "a", scopes: permissions)
            }
        }
    }
}

extension ServiceLifecycleTests {
    @Test func lockedCredentialsAndMissingPinnedProfileNeverTriggerAReplacement() async throws {
        struct Locked: ServiceCredentialsStore {
            func load(key: String) throws -> Data? { throw CocoaError(.fileReadNoPermission) }
            func replace(_ data: Data, key: String) throws { throw CocoaError(.fileWriteNoPermission) }
            func insert(_ data: Data, key: String) -> Bool {
                Issue.record("A failed Keychain read must not provision new credentials")
                return false
            }
        }
        let locked = Script([.success(Script.vacant)])
        let unavailable = locked.service(credentials: Locked())
        await #expect(throws: Failure.credentials) { try await unavailable.ensure() }

        let credentials = MemoryServiceCredentials()
        let profile = ServiceProfile(
            url: URL.temporaryDirectory.appending(path: UUID().uuidString), store: credentials)
        _ = try profile.load(allowCreation: true)
        let saved = try ServiceReport.read(Data(Script.launched.utf8)).endpoint(external: false, ensuring: true)
        try profile.remember(saved)
        let absent = Script([.success(Script.vacant)])
        let service = LocalService(helper: absent.helper, target: .profile(profile))
        await #expect(throws: Failure.changed) { try await service.ensure() }
        #expect(await absent.calls.count == 1)
    }

    @Test func lastWaiterCancelsTheControllerAndDiscardsItsLateAnswer() async throws {
        let log = Mutex([String]())
        let script = Script([.success(Script.vacant), .success(String(Script.launched))])
        let helper = ServiceHelper { args, input in
            let first = log.withLock { calls in
                calls.append(args[0])
                return calls.count == 1
            }
            guard first else { return try await script.helper.invoke(args, input) }
            do {
                try await Task.sleep(for: .seconds(5))
                throw Failure.unavailable
            } catch is CancellationError {
                log.withLock { $0.append("cancelled") }
                return Data(#"{"state":"occupied"}"#.utf8)
            }
        }
        let profile = ServiceProfile(
            url: URL.temporaryDirectory.appending(path: UUID().uuidString), store: MemoryServiceCredentials())
        let service = LocalService(helper: helper, target: .profile(profile))
        let initial = Task { try await service.session() }
        defer { initial.cancel() }
        let deadline = ContinuousClock.now + .seconds(3)
        while log.withLock({ $0.isEmpty }), ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        try #require(log.withLock { $0.first } == "discover")
        initial.cancel()
        await #expect(throws: CancellationError.self) { try await initial.value }
        while log.withLock({ $0.count < 2 }), ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        try #require(log.withLock { $0.last } == "cancelled")
        let fresh = try await service.ensure()
        #expect(fresh.started)
        #expect(log.withLock { $0 } == ["discover", "cancelled", "discover", "ensure"])
    }
}
