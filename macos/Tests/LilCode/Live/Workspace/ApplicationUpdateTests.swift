import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
@Suite(.enabled(if: RustWorkspace.enabled), .serialized, .dependencies(workspaceDependencies))
struct ApplicationUpdateTests {
    @Test func cancelledInstallationReleasesEditorsAndRelaunchRestoresOneTurn() async throws {
        try await RustWorkspace.withWorkspace { fixture in
            let root = fixture.profileURL.deletingLastPathComponent()
            let app = LiveApplication.hidden(root: root, service: fixture.service)
            defer { app.closeHiddenWindows() }
            let access = try await fixture.access()
            try app.open(access, restoring: [])
            let window = try #require(app.windows.values.first)
            try await eventually("Connected before update") { window.display.canSend }
            let content = try #require(window.surface.window.contentView as? Content)
            content.model.draft.text = "hello"
            content.model.perform(.send)
            try await eventually("Wait for the service to finish the first turn") {
                window.display.selected != nil && window.display.canSend && !window.busy
                    && window.snapshot.threads.first?.knownStatus == .completed
            }
            let id = try #require(window.display.selected)
            window.handle(.edit(id, .init(text: "follow up")))
            #expect(app.installationBlocker() != nil)
            try #require(await app.prepareForInstall() == nil)
            #expect(app.installationBlocker() == nil && window.locked)
            #expect(try await fixture.service.discover() == .vacant)

            // Sparkle abandoned its attempt after the atomic idle stop.
            app.endInstallationAttempt()
            #expect(!window.locked && app.installationBlocker() != nil)
            let replacement = try await fixture.service.ensure()
            let instance = try #require(replacement.instanceID)
            do {
                #expect(instance != fixture.instanceID && replacement.deviceID == access.scope.deviceID)
                await #expect(throws: ServiceFailure.changed) {
                    try await fixture.service.stop(instanceID: fixture.instanceID)
                }
                window.handle(.recover(.reconnect))
                try await eventually("An explicit reconnect should attach to the new instance") {
                    app.reconnecting.isEmpty && window.access.session.endpoint.instanceID == instance
                        && window.display.canSend && window.surface.input == "follow up"
                }
                window.handle(.edit(id, .init(text: "revised follow up")))
                try #require(await app.prepareForInstall() == nil)
                #expect(app.applicationShouldTerminate(NSApp) == .terminateNow)
                #expect(try await fixture.service.discover() == .vacant)
            } catch {
                try? await fixture.service.stop(instanceID: instance)
                throw error
            }
            app.applicationWillTerminate(Notification(name: NSApplication.willTerminateNotification))

            let next = try await fixture.service.ensure()
            let restarted = try #require(next.instanceID)
            do {
                let reopened = LiveApplication.hidden(root: root, service: fixture.service)
                defer { reopened.closeHiddenWindows() }
                let session = try await fixture.service.session(
                    projectID: fixture.projectID, accountID: fixture.accountID, scopes: Array(access.grant.scopes))
                let restored = try await WorkspaceAccess.open(
                    service: fixture.service, session: session, projectID: fixture.projectID,
                    accountID: fixture.accountID,
                    agent: "fake", project: access.project, account: access.account, isSubscription: false)
                #expect(restarted != instance && restored.scope == access.scope)
                try reopened.open(restored, restoring: try await reopened.store.load(restored.scope))
                let saved = try #require(reopened.windows[window.id])
                try await eventually("Restore the saved selection and the unsent edit") {
                    saved.display.canSend && saved.display.selected == id
                        && saved.surface.input == "revised follow up"
                }
                #expect(try await restored.api.readTranscript(id: id).turns.count == 1)
                #expect(try await restored.api.listThreads(projectID: fixture.projectID).count == 1)
                try await fixture.service.stop(instanceID: restarted)
            } catch {
                try? await fixture.service.stop(instanceID: restarted)
                throw error
            }
        }
    }
}
