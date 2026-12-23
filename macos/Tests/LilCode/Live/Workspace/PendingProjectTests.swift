import AppKit
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

@MainActor
struct PendingProjectTests {
    @Test(arguments: [false, true])
    func savedNamesStayInertUntilTheServiceVerifiesProjects(hasAccount: Bool) async throws {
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
        let list = try #require(content.sidebar.projects?.list)
        #expect(list.items.map(\.title) == [fixture.project.lastPathComponent])

        // Failure to open the service must leave the saved name visible and inert.
        await app.opening?.value
        await app.discovery?.value
        await app.sidebarUpdates?.value
        draft.surface.window.layoutIfNeeded()
        #expect(app.catalog.projects.isEmpty && app.catalog.history.isEmpty)
        #expect(content.model.connection?.state.projects.isEmpty == true)
        #expect(!list.allowsKeyboardFocus && list.selectedID == nil)
        let item = try #require(list.items.first)
        #expect(item.id != saved.id && item.toolTip == nil)
        let row = try #require(list.row(for: item.id))
        #expect(row.accessibilityRole() == .staticText && !row.accessibilityPerformPress())
        list.activate(item.id)
        list.activate(item.id, via: .keyboard)
        content.model.perform(.chooseProject(saved.id))
        #expect(app.switching.isEmpty && draft.project == nil && draft.input.access == .none)
        #expect(list.selectedID == nil && content.composer.access.isHidden)

        var verified = WorkspaceCatalog(deviceID: "device")
        if hasAccount {
            verified.projects = [.init(id: saved.id, name: saved.url.lastPathComponent, path: saved.url.path)]
        }
        app.updateCatalog(verified)
        #expect(list.items.map(\.id) == verified.projects.map(\.id))
        #expect(list.isHidden == verified.projects.isEmpty && list.allowsKeyboardFocus)
        #expect(draft.project == nil && draft.input.access == .none)
    }
}
