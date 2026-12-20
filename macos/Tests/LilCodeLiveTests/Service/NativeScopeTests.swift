import Foundation
import Testing

@testable import LilCodeLive

struct NativeScopeTests {
    private let project = NativeScope(projectID: "p", accountID: "a", agent: "codex", isSubscription: true)
    private let account = NativeScope(projectID: nil, accountID: "a", agent: "codex", isSubscription: true)
    private let local = ["kind": "local"]
    private let worktree = ["kind": "newWorktree", "base": "refs/heads/topic"]

    @Test func projectSelectionAndTurnAccessAreIndependent() throws {
        for access in ["none", "read", "edit"] {
            let request = try start(access, location: local, projectID: "p")
            #expect(try project.followUp(method: "thread.start", body: request) == nil)
            #expect(throws: ServiceFailure.self) { try account.followUp(method: "thread.start", body: request) }
            let followUp = try turn(access)
            #expect(try project.followUp(method: "turn.start", body: followUp) == "t")
            let withoutFolder = try start(access, location: local, projectID: nil)
            #expect(throws: ServiceFailure.denied) {
                try project.followUp(method: "thread.start", body: withoutFolder)
            }
            if access == "none" {
                #expect(try account.followUp(method: "thread.start", body: withoutFolder) == nil)
                #expect(try account.followUp(method: "turn.start", body: followUp) == "t")
            } else {
                #expect(throws: ServiceFailure.invalidRequest) {
                    try account.followUp(method: "thread.start", body: withoutFolder)
                }
                #expect(throws: ServiceFailure.invalidRequest) {
                    try account.followUp(method: "turn.start", body: followUp)
                }
            }
        }
    }

    @Test func worktreesRequireAnExplicitProjectAndAccessToCreate() throws {
        for access in ["read", "edit"] {
            let request = try start(access, location: worktree, projectID: "p")
            #expect(try project.followUp(method: "thread.start", body: request) == nil)
        }
        for location in [worktree, ["kind": "newWorktree"], ["kind": "local", "base": "main"], ["kind": "other"]] {
            let request = try start("none", location: location, projectID: "p")
            #expect(throws: ServiceFailure.denied) { try project.followUp(method: "thread.start", body: request) }
            let withoutFolder = try start("none", location: location, projectID: nil)
            #expect(throws: ServiceFailure.denied) {
                try account.followUp(method: "thread.start", body: withoutFolder)
            }
        }

        // Revoking access does not change the thread's original location.
        let current = Data(
            """
            {"thread":{"threadId":"t","ownerId":"d","projectId":"p","accountId":"a","agent":"codex",
            "location":{"kind":"newWorktree","base":"main"},"access":"none"}}
            """.utf8)
        try project.checkThread(current, threadID: "t", ownerID: "d")
        #expect(throws: ServiceFailure.denied) { try account.checkThread(current, threadID: "t", ownerID: "d") }
        for field in [#""archived":true"#, #""imported":{}"#] {
            let changed = String(decoding: current, as: UTF8.self).replacingOccurrences(
                of: #""access":"none""#, with: #""access":"none",\#(field)"#)
            #expect(throws: ServiceFailure.denied) {
                try project.checkThread(Data(changed.utf8), threadID: "t", ownerID: "d")
            }
        }
    }

    @Test func turnsRequireBothAnExplicitChoiceAndTheObservedHead() throws {
        for request in try [
            turn(nil), turn("unknown"), turn("none", head: nil), turn("edit", head: ""),
            turn("none", extra: ["accountId": "b"]), turn("none", extra: ["projectId": "other"]),
            turn("none", extra: ["location": local]),
        ] {
            #expect(throws: ServiceFailure.invalidRequest) {
                try project.followUp(method: "turn.start", body: request)
            }
        }
        let attachments = try turn("none", extra: ["attachmentIds": [String(repeating: "a", count: 64)]])
        #expect(throws: ServiceFailure.invalidRequest) {
            try account.followUp(method: "turn.start", body: attachments)
        }
    }

    @Test func billingMethodAndProviderMustMatchTheSavedAccountOnEveryAttempt() throws {
        let key = NativeScope(projectID: "p", accountID: "a", agent: "codex", isSubscription: false)
        func accounts(_ auth: String, _ status: String, provider: String = "openai") -> Data {
            Data(
                """
                {"accounts":[{"accountId":"a","agent":"codex","provider":"\(provider)","name":"Personal",
                "auth":"\(auth)","credentialStatus":"\(status)"}]}
                """.utf8)
        }
        let login = accounts("subscription", "localLogin")
        let api = accounts("apiKey", "apiKey")
        try project.checkAccount(login)
        try key.checkAccount(api)
        #expect(throws: ServiceFailure.denied) { try key.checkAccount(login) }
        #expect(throws: ServiceFailure.denied) { try project.checkAccount(api) }
        for invalid in [
            accounts("apiKey", "localLogin"), accounts("subscription", "apiKey"),
            accounts("subscription", "reauthenticationRequired"), accounts("apiKey", "credentialConflict"),
            accounts("subscription", "localLogin", provider: "anthropic"), Data(#"{"accounts":[]}"#.utf8),
        ] {
            #expect(throws: ServiceFailure.denied) { try project.checkAccount(invalid) }
            #expect(throws: ServiceFailure.denied) { try key.checkAccount(invalid) }
        }
    }

    private func start(_ access: String, location: [String: String], projectID: String?) throws -> Data {
        var body: [String: Any] = [
            "requestId": "id", "prompt": "test", "access": access, "location": location, "accountId": "a",
        ]
        body["projectId"] = projectID
        return try JSONSerialization.data(withJSONObject: body)
    }

    private func turn(_ access: String?, head: String? = "u", extra: [String: Any] = [:]) throws -> Data {
        var body = extra
        body["requestId"] = "id"
        body["prompt"] = "test"
        body["threadId"] = "t"
        body["access"] = access
        body["expectedHeadTurnId"] = head
        return try JSONSerialization.data(withJSONObject: body)
    }
}
