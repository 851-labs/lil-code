import Foundation
import LilCodeSDK
import Testing

@testable import LilCodeLive

struct ServiceProcessTests {
    @Test func aCancelledControllerReturnsPromptlyWithoutCallingStop() async throws {
        let root = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let fixture = try writeHelper(
            """
            test "$1" = service && test "$2" = discover || exit 9
            echo started > "$4"
            exec /bin/sleep 20
            """, inside: root)
        let marker = root.appending(path: "started")
        let helper = ServiceHelper(url: fixture)
        let work = Task { try await helper.invoke(["discover", "--profile", marker.path], Data()) }
        defer { work.cancel() }
        let deadline = ContinuousClock.now + .seconds(5)
        while !FileManager.default.fileExists(atPath: marker.path), ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        try #require(FileManager.default.fileExists(atPath: marker.path))
        let cancelled = ContinuousClock.now
        work.cancel()
        await #expect(throws: CancellationError.self) { try await work.value }
        #expect(ContinuousClock.now - cancelled < .seconds(3))
    }

    @Test func privateInputIsPipedAndReflectedErrorsAreDiscarded() async throws {
        let root = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let fixture = try writeHelper(
            """
            test "$#" -eq 3 || exit 9
            if [ "$2" = discover ]; then
                exec /bin/cat
            fi
            /bin/cat >&2
            exit 1
            """, inside: root)
        let helper = ServiceHelper(url: fixture)
        let largeInput = Data(repeating: 65, count: 256 * 1024)
        let result = try await helper.invoke(["discover", "--external"], largeInput)
        #expect(result == largeInput)
        await #expect(throws: ServiceFailure.unavailable) {
            try await helper.invoke(["ensure", "--external"], Data("private-test-value".utf8))
        }
    }

    @Test func onlyAStaleTurnReturnsTheHeadConflictWithoutItsDiagnostic() async throws {
        let root = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let fixture = try writeHelper(
            """
            echo 'Error: HTTP 409 stale_turn — private diagnostic' >&2
            exit 1
            """, inside: root)
        let helper = ServiceHelper(url: fixture)
        let arguments = ["api", "--profile", root.path, "--instance", ServiceScript.id, "call"]
        await #expect(throws: LilCodeAPI.Failure.server(status: 409, code: "stale_turn", message: nil)) {
            try await helper.invoke(arguments + ["turn.start", "-"], Data())
        }
        await #expect(throws: ServiceFailure.unavailable) {
            try await helper.invoke(arguments + ["thread.start", "-"], Data())
        }
    }

    @Test func aRevokedLoginLetsTheComposerOfferAccountRecovery() async throws {
        let root = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let fixture = try writeHelper("echo 'Error: HTTP 409 reauth_required — private' >&2; exit 1", inside: root)
        let helper = ServiceHelper(url: fixture)
        await #expect(throws: ServiceFailure.denied) {
            try await helper.invoke(
                ["api", "--profile", root.path, "--instance", ServiceScript.id, "call", "thread.start", "-"],
                Data())
        }
    }

    @Test func fastConcurrentControllerExitsCannotLoseCompletion() async throws {
        let root = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let helper = ServiceHelper(url: try writeHelper("echo done", inside: root))
        try await withThrowingTaskGroup(of: Data.self) { group in
            for _ in 0..<8 { group.addTask { try await helper.invoke(["discover"], Data()) } }
            for try await output in group { #expect(output == Data("done\n".utf8)) }
        }
    }

    @Test func missingOrRedirectedHelperAndProfileCannotLaunch() async throws {
        let root = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let link = root.appending(path: "alias")
        let service = LocalService(
            helperURL: link, profileURL: root.appending(path: "profile"), credentials: MemoryServiceCredentials())
        await #expect(throws: ServiceFailure.missingHelper) { try await service.ensure() }
        let fixture = try writeHelper("exit 9", inside: root)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: fixture)
        await #expect(throws: ServiceFailure.missingHelper) { try await service.ensure() }

        let folder = root.appending(path: "redirect")
        try FileManager.default.createSymbolicLink(at: folder, withDestinationURL: root)
        let redirected = LocalService(
            helperURL: fixture, profileURL: folder.appending(path: "private"),
            credentials: MemoryServiceCredentials())
        await #expect(throws: ServiceFailure.denied) { try await redirected.ensure() }
    }

    @Test func externalAuthorizationRejectsAnyOtherDestinationOrIdentity() async throws {
        let expected = "http://127.0.0.1:8744"
        let token = UUID().uuidString
        let helper = ServiceHelper { args, input in
            #expect(args == ["ensure", "--external"])
            let value = try JSONDecoder().decode([String: String].self, from: input)
            let isPrivate = value["token"] == token && value["deviceId"] == "expected" && value["url"] == expected
            #expect(isPrivate)
            return Data(#"{"state":"external","url":"http://127.0.0.1:8744","version":1,"deviceId":"wrong"}"#.utf8)
        }
        for destination in [
            "https://127.0.0.1:8744", "http://127.0.0.1:0", "http://user@127.0.0.1:8744", "http://localhost:8744",
            "http://127.0.0.1:8744/path", "http://127.0.0.1:8744/?query", "http://192.0.2.10:8744", expected,
        ] {
            let url = try #require(URL(string: destination))
            let service = LocalService(
                helper: helper, target: .external(.init(url: url, deviceId: "expected", token: token)))
            let failure: ServiceFailure = destination == expected ? .changed : .invalidRequest
            await #expect(throws: failure) { try await service.ensure() }
            await #expect(throws: ServiceFailure.denied) {
                try await service.ownerCall("account.list", body: Data("{}".utf8), instanceID: "other")
            }
        }
    }

    private func writeHelper(_ source: String, inside root: URL) throws -> URL {
        let fixture = root.appending(path: "test-helper")
        try Data("#!/bin/sh\n\(source)\n".utf8).write(to: fixture)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: fixture.path)
        return fixture
    }
}
