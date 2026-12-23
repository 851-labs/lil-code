import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
struct PendingProjectTests {
    @Test(arguments: [false, true])
    func savedProjectsOnlyAppearAfterServiceVerification(hasAccount: Bool) async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let selection = try fixture.selection()
        let peer = SetupPeer(selection, folder: fixture.project)
        let saved = try await fixture.setup.register(fixture.project, using: peer)
        if hasAccount { _ = try await fixture.setup.connect(selection, using: peer) }
        let service = LocalService(
            helperURL: fixture.root.appending(path: "missing"),
            profileURL: fixture.root.appending(path: "profile"),
            credentials: MemoryServiceCredentials(), launch: hasAccount ? selection.launch : .init(tools: [:]))
        let app = LiveApplication.hidden(root: fixture.root, service: service, setup: fixture.setup)
        defer { app.closeHiddenWindows() }
        app.presentSetup(restoring: true)
        await app.opening?.value
        let draft = try #require(app.draftWindows.values.first)
        let content = try #require(draft.surface.window.contentView as? Content)
        let picker = content.context.project
        #expect(picker.options.map(\.id) == ["none", "add", "manage"] && app.panel == nil)

        await app.opening?.value
        await app.discovery?.value
        await app.sidebarUpdates?.value
        draft.surface.window.layoutIfNeeded()
        #expect(app.catalog.projects.isEmpty && app.catalog.history.isEmpty)
        #expect(content.model.connection?.state.projects.isEmpty == true)
        #expect(picker.options.map(\.id) == ["none", "add", "manage"] && picker.selectedID == "none")
        #expect(try fixture.setup.savedProjects().map(\.id) == [saved.id])
        content.model.perform(.chooseProject(saved.id))
        #expect(app.switching.isEmpty && draft.project == nil && draft.input.access == .none)
        #expect(picker.selectedID == "none" && content.composer.access.isHidden)

        var verified = WorkspaceCatalog(deviceID: "device")
        if hasAccount {
            verified.projects = [.init(id: saved.id, name: saved.url.lastPathComponent, path: saved.url.path)]
        }
        app.updateCatalog(verified)
        #expect(
            picker.options.map(\.id) == ["none"] + verified.projects.map { "folder:" + $0.id } + ["add", "manage"])
        #expect(picker.isEnabled && !content.context.isHidden)
        #expect(draft.project == nil && draft.input.access == .none)
    }
}
