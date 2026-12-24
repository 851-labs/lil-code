import Foundation
import Testing

@testable import LilCodeLive

struct SetupStopTests {
    private typealias Script = ServiceScript

    @Test func recoveryNeverAdoptsAnUnknownOrExternalProcess() async throws {
        let script = Script([
            .success(Script.vacant), .success(String(Script.reused)),
            .success(Script.ready), .failure(.configurationMismatch),
        ])
        let service = script.service()
        let attached = try await service.ensure()
        #expect(!attached.started)
        #expect(await service.setupStop(after: LocalSetupError.conversationAccessUnsupported(attached)) == nil)
        await #expect(throws: ServiceFailure.configurationMismatch) { try await service.ensure() }
        #expect(await service.setupStop(after: ServiceFailure.configurationMismatch) == nil)
        let external = LocalService(
            helper: script.helper,
            target: .external(ExternalService(url: attached.url, deviceId: attached.deviceID, token: "fixture")))
        #expect(await external.setupStop(after: ServiceFailure.configurationMismatch) == nil)
        #expect(await external.setupStop(after: LocalSetupError.conversationAccessUnsupported(attached)) == nil)
        #expect(await script.calls.map { $0.args[0] } == ["discover", "ensure", "discover", "ensure"])
    }

    @Test func onlyTheFailedSetupInstanceCanBeStopped() async throws {
        let moved = Script.ready.replacingOccurrences(of: ":5531", with: ":5532")
        let replacement = Script.ready.replacingOccurrences(of: Script.id, with: UUID().uuidString.lowercased())
        for reply in [Script.vacant, moved, replacement] {
            let script = Script([
                .success(Script.vacant), .success(String(Script.launched)),
                .success(Script.ready), .failure(.configurationMismatch),
                .success(Script.ready), .success(reply),
            ])
            let profile = ServiceProfile(
                url: URL.temporaryDirectory.appending(path: UUID().uuidString), store: MemoryServiceCredentials())
            let old = LocalService(helper: script.helper, target: .profile(profile))
            let launched = try await old.ensure()

            let next = LocalService(helper: script.helper, target: .profile(profile))
            await #expect(throws: ServiceFailure.configurationMismatch) { try await next.ensure() }
            #expect(await next.setupStop(after: LocalSetupError.conversationAccessUnsupported(launched)) == nil)
            let request = try #require(await next.setupStop(after: ServiceFailure.configurationMismatch))
            // The failed attachment never confers ordinary owner API authority.
            await #expect(throws: ServiceFailure.denied) { try await next.stop(instanceID: Script.id) }
            await #expect(throws: ServiceFailure.changed) { try await next.stopForSetup(request) }
            #expect(await script.calls.filter { $0.args.first == "stop" }.isEmpty)
        }
    }

    @Test func lostLaunchReceiptAndBusyServerCannotBeOverridden() async throws {
        let script = Script([
            .success(Script.vacant), .success(String(Script.launched)), .success(Script.ready),
            .success(Script.ready), .failure(.busy), .success(Script.ready),
        ])
        let profile = ServiceProfile(
            url: URL.temporaryDirectory.appending(path: UUID().uuidString), store: MemoryServiceCredentials())
        let service = LocalService(helper: script.helper, target: .profile(profile))
        let original = try await service.ensure()
        for failure in [
            ServiceFailure.unavailable, .denied, .credentials, .occupied, .busy, .incompatible,
            .configurationMismatch,
        ] {
            #expect(await service.setupStop(after: failure) == nil)
        }
        let other = ServiceEndpoint(
            url: original.url, deviceID: original.deviceID, instanceID: UUID().uuidString.lowercased(),
            version: original.version, started: false)
        #expect(await service.setupStop(after: LocalSetupError.conversationAccessUnsupported(other)) == nil)
        let request = try #require(
            await service.setupStop(after: LocalSetupError.conversationAccessUnsupported(original)))
        await #expect(throws: ServiceFailure.busy) { try await service.stopForSetup(request) }
        try profile.remember(
            ServiceEndpoint(
                url: original.url, deviceID: original.deviceID, instanceID: UUID().uuidString.lowercased(),
                version: original.version, started: true))
        await #expect(throws: ServiceFailure.changed) { try await service.stopForSetup(request) }
        let calls = await script.calls.filter { $0.args.first == "stop" }
        try #require(calls.count == 1)
        #expect(calls[0].args == ["stop", "--profile", profile.url.path, "--instance", Script.id])
        #expect(!calls[0].unlock && calls[0].body.isEmpty)
    }
}
