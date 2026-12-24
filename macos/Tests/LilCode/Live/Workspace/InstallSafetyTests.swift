import AppKit
import DependenciesTestSupport
import LilCodeSDK
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

extension RustWorkspace {
    /// Test fixture only. The application never asks for terminal or
    /// grant-revocation authority, even through its setup channel.
    func simulateOtherClient(_ method: String, parameters: [String: String]) async throws -> Data {
        guard ["terminal.open", "terminal.close", "client.revoke"].contains(method) else {
            throw ServiceFailure.denied
        }
        let profile = ServiceProfile(url: profileURL, store: credentials)
        let input =
            try profile.controlLine()
            + JSONEncoder().encode(
                parameters.merging(["requestId": UUID().uuidString]) { _, new in new })
        let helper = ServiceHelper(url: helperURL)
        return try await helper.invoke(
            ["api", "--profile", profileURL.path, "--instance", instanceID, "call", method, "-"], input)
    }
}

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct InstallSafetyTests {
    @Test func ordinaryQuitPreservesTurnsAndApprovalsWhileUpdatesWait() async throws {
        _ = NSApplication.shared
        try await RustWorkspace.withWorkspace { fixture in
            let access = try await fixture.access()
            let store = fixture.draftStore
            let window = LiveWindow(access: access, feed: access.feed(), store: store, saved: .init())
            defer {
                window.disconnect()
                window.surface.window.close()
            }
            let safety = InstallSafety()
            let draft = "This must be preserved."
            try await eventually("Ready before starting a turn") { window.display.canSend }
            window.handle(.edit(nil, .init(text: draft)))
            for prompt in ["wait", "ask"] {
                let turn = try await fixture.api.prepareThreadStart(
                    accountID: fixture.accountID, prompt: prompt, projectID: fixture.projectID,
                    access: prompt == "ask" ? .edit : .none
                ).send()
                try await eventually("A run or pending approval must block installation") {
                    window.snapshot.transcripts[turn.threadID]?.thread.knownStatus
                        == (prompt == "ask" ? .waiting : .running)
                }
                #expect(await safety.prepare(windows: [window], unchanged: { true }) != nil)
                #expect(!safety.frozen)
                #expect(await safety.saveForQuit([window]) == nil)
                let restored = try await store.load(access.scope)
                #expect(restored.first?.fresh.text == draft)
                #expect(
                    try await fixture.api.readTranscript(id: turn.threadID).thread.knownStatus
                        == (prompt == "ask" ? .waiting : .running))
                try await fixture.api.prepareTurnCancel(threadID: turn.threadID, turnID: turn.turnID).send()
                _ = try await fixture.waitFor(turn, status: .cancelled)
            }
        }
    }

    @Test func atomicStopRefusesAnotherClientsTerminalThenSavesAllWindows() async throws {
        _ = NSApplication.shared
        try await RustWorkspace.withWorkspace { fixture in
            let access = try await fixture.access()
            let feed = access.feed()
            let store = fixture.draftStore
            let windows = (0..<4).map { _ in
                LiveWindow(access: access, feed: feed, store: store, saved: .init())
            }
            defer {
                for window in windows {
                    window.disconnect()
                    window.surface.window.close()
                }
            }
            let safety = InstallSafety()
            try await eventually("Every window should be observing") { windows.allSatisfy { $0.display.canSend } }
            for (index, window) in windows.enumerated() {
                window.handle(.edit(nil, .init(text: "Draft \(index)")))
            }
            let data = try await fixture.simulateOtherClient(
                "terminal.open", parameters: ["projectId": fixture.projectID])
            struct Terminal: Decodable { let terminalId: String }
            let terminal = try JSONDecoder().decode(Terminal.self, from: data)
            let reason = await safety.prepare(windows: windows, unchanged: { true })
            _ = try await fixture.simulateOtherClient(
                "terminal.close", parameters: ["terminalId": terminal.terminalId])
            #expect(reason?.contains("terminal") == true)
            #expect(!safety.frozen && windows.allSatisfy { !$0.locked })
            #expect(try await fixture.api.currentClient().clientID == access.scope.clientID)
            let stale = await safety.prepare(windows: windows, unchanged: { false })
            #expect(stale != nil)
            let outcome = await safety.prepare(windows: windows, unchanged: { true })
            try #require(outcome == nil)
            #expect(safety.frozen && safety.blocker(windows: windows) == nil)
            #expect(try await fixture.service.discover() == .vacant)
            let reopened = try await store.load(access.scope)
            #expect(Set(reopened.map(\.fresh.text)) == Set((0..<4).map { "Draft \($0)" }))
            let content = try #require(windows[0].surface.window.contentView as? Content)
            content.model.perform(.send)
            #expect(!windows[0].busy)
            #expect(safety.blocker(windows: Array(windows.dropLast())) != nil)
            windows[0].drafts.edit(.init(text: "Late change"), in: nil, hasProject: false, canApprove: false)
            #expect(safety.blocker(windows: windows) != nil)
        }
    }

    @Test func externalSessionNeverStopsTheOwnerAndRevocationRetainsInput() async throws {
        _ = NSApplication.shared
        try await RustWorkspace.withWorkspace { fixture in
            let endpoint = fixture.session.endpoint
            let service = LocalService(
                helperURL: fixture.helperURL, externalURL: endpoint.url,
                deviceID: endpoint.deviceID, token: fixture.session.token)
            let session = try await service.session()
            let access = try await WorkspaceAccess.open(
                service: service, session: session, projectID: fixture.projectID, accountID: fixture.accountID,
                agent: "fake", project: "Example", account: "External", isSubscription: false,
                projectURL: fixture.projectURL)
            let store = fixture.draftStore
            let window = LiveWindow(access: access, feed: access.feed(), store: store, saved: .init())
            defer {
                window.disconnect()
                window.surface.window.close()
            }
            try await eventually("Connected external client") { window.display.canSend }
            let safety = InstallSafety()
            #expect(await safety.prepare(windows: [window], unchanged: { true }) == nil)
            #expect(try await fixture.api.currentClient().clientID == access.scope.clientID)
            safety.resume([window])
            window.handle(.edit(nil, .init(text: "Preserve even on revocation")))
            _ = try await fixture.simulateOtherClient(
                "client.revoke", parameters: ["clientId": access.scope.clientID])
            await window.feed.refresh()
            try await eventually("Revoked grant should invalidate snapshots") { window.snapshot.phase == .denied }
            #expect(!window.display.canSend)
            #expect(window.surface.input == "Preserve even on revocation")
            #expect(await safety.prepare(windows: [window], unchanged: { true }) != nil)
            #expect(await safety.saveForQuit([window]) == nil)
            #expect(try await store.load(access.scope).first?.fresh.text == "Preserve even on revocation")
        }
    }
}
