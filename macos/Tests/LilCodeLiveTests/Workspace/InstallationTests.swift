import AppKit
import DependenciesTestSupport
import Testing

@testable import LilCodeClient
@testable import LilCodeLive

struct InstallationTests {
    @Test func onlyTheDistributionIDSelectsTheProductionProfile() throws {
        let production = AppEdition(bundleIdentifier: "com.dylanplayer.lil-code")
        #expect(production == .production)
        #expect(production.name == "Lil Code")
        for id in ["com.dylanplayer.lil-code.dev", "other", nil] {
            #expect(AppEdition(bundleIdentifier: id) == .development)
        }
        #expect(AppEdition.development.name == "Lil Code Dev")
        let base = URL.temporaryDirectory
        let prod = LocalInstallation(production, support: base)
        let dev = LocalInstallation(.development, support: base)
        #expect(prod.settings.path == base.appending(path: "Lil Code Profile 2/Accounts.json").path)
        #expect(prod.drafts.path == base.appending(path: "Lil Code Profile 2/Drafts").path)
        #expect(prod.profile.path == base.appending(path: "Lil Code Profile 2/Local Service").path)
        #expect(prod.keychainService == "com.dylanplayer.lil-code.profile-2.local-service")
        #expect(prod.preferencesDomain == "com.dylanplayer.lil-code.profile-2")
        #expect(dev.preferencesDomain == nil)
        #expect(dev.keychainService == "com.dylanplayer.lil-code.dev.local-service")
        #expect(dev.root.path == base.appending(path: "Lil Code Dev").path)
        #expect(LocalService.defaultProfileURL == LocalInstallation.current.profile)
        #expect(DraftStore.defaultDirectory == LocalInstallation.current.drafts)
        #expect(LocalSetup.defaultSettingsURL == LocalInstallation.current.settings)
        // Construct the store without querying the login Keychain.
        #expect(KeychainServiceCredentials().service == LocalInstallation.current.keychainService)
    }

    @Test(.enabled(if: ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"] != nil))
    func productionUpgradePreservesThePreviousProfile() async throws {
        let helper = try #require(ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"])
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let previous = fixture.root.appending(path: "Lil Code")
        let files = ["Local Service/state.sqlite", "Drafts/earlier.json", "Workspace.json"]
        let prod = LocalInstallation(.production, support: fixture.root)
        #expect(!prod.hasPreviousProfile)
        for name in files {
            let url = previous.appending(path: name)
            try FileManager.default.createDirectory(
                at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(name.utf8).write(to: url)
        }
        #expect(prod.hasPreviousProfile)
        #expect(!LocalInstallation(.development, support: fixture.root).hasPreviousProfile)
        let credentials = MemoryServiceCredentials()
        func startAndStop(_ installation: LocalInstallation) async throws -> String {
            let service = LocalService(
                helperURL: URL(filePath: helper), profileURL: installation.profile,
                credentials: credentials, launch: ServiceLaunch(tools: [:]))
            let endpoint = try await service.ensure()
            let id = try #require(endpoint.instanceID)
            try await service.stop(instanceID: id)
            return endpoint.deviceID
        }
        let device = try await startAndStop(prod)
        let setup = LocalSetup(settingsURL: prod.settings)
        let drafts = DraftStore(directory: prod.drafts)
        let scope = DraftScope(deviceID: device, clientID: "client", projectID: "project", accountID: "account")
        let window = SavedWindow(selected: "thread", fresh: .init(text: "New draft"))
        #expect(try setup.saved() == nil)
        #expect(try await drafts.load(scope).isEmpty)
        let selection = try fixture.selection()
        _ = try await setup.connect(selection, using: SetupPeer(selection, device: device))
        try await drafts.save([window], for: scope)
        try await drafts.flush()

        let reopened = LocalInstallation(.production, support: fixture.root)
        #expect(try await startAndStop(reopened) == device)
        #expect(try LocalSetup(settingsURL: reopened.settings).saved() == selection)
        #expect(try await DraftStore(directory: reopened.drafts).load(scope) == [window])
        for name in files {
            #expect(try Data(contentsOf: previous.appending(path: name)) == Data(name.utf8))
        }
        let paths = try FileManager.default.subpathsOfDirectory(atPath: previous.path)
        #expect(Set(paths) == Set(files + ["Local Service", "Drafts"]))
    }

    @MainActor @Test(.dependencies(workspaceDependencies))
    func existingUsersSeeTheReconnectNoticeOnlyOnFirstRun() async throws {
        _ = NSApplication.shared
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let prod = LocalInstallation(.production, support: fixture.root)
        let domain = "test-" + UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: domain))
        defer { defaults.removePersistentDomain(forName: domain) }
        func launch() async -> LiveApplication {
            let app = LiveApplication(
                setup: LocalSetup(settingsURL: prod.settings), store: DraftStore(directory: prod.drafts),
                preferences: defaults, installation: prod,
                makeService: { launch in
                    LocalService(
                        helperURL: fixture.root.appending(path: "missing"), profileURL: prod.profile,
                        credentials: MemoryServiceCredentials(), launch: launch)
                })
            app.presentWindows = false
            app.detectProviders = { [:] }
            app.presentSetup(restoring: true)
            await app.opening?.value
            return app
        }
        let fresh = await launch()
        let original = try #require(fresh.panel?.welcome)
        #expect(!original.subviews.compactMap { $0 as? NSTextField }.contains { $0.stringValue.contains("0.1.0") })
        fresh.closeHiddenWindows()

        let old = fixture.root.appending(path: "Lil Code")
        try FileManager.default.createDirectory(at: old, withIntermediateDirectories: false)
        try Data("previous".utf8).write(to: old.appending(path: "Workspace.json"))
        let upgrade = await launch()
        defer { upgrade.closeHiddenWindows() }
        let welcome = try #require(upgrade.panel?.welcome)
        welcome.layoutSubtreeIfNeeded()
        let notice = try #require(
            welcome.subviews.compactMap { $0 as? NSTextField }.first { $0.stringValue.contains("0.1.0") })
        #expect(notice.stringValue.contains("Reconnect"))
        #expect(notice.fittingSize.height <= notice.bounds.height)
        #expect(notice.fittingSize.width <= notice.bounds.width)
        #expect(notice.frame.maxY < welcome.start.frame.minY)
        #expect(welcome.window?.firstResponder === welcome.start)
        welcome.start.performClick(nil)
        #expect(upgrade.panel == nil && upgrade.draftWindows.count == 1)

        let next = await launch()
        defer { next.closeHiddenWindows() }
        #expect(next.panel == nil && next.draftWindows.count == 1)
        #expect(prod.hasPreviousProfile)
    }

    @Test func previewBundlesArePrivateToTheirOwnInstallation() {
        let support = FileManager.default.temporaryDirectory
        let prefix = AppEdition.development.rawValue + ".preview."
        let id = prefix + UUID().uuidString.lowercased()
        let first = LocalInstallation(.development, support: support, bundleID: id)
        let again = LocalInstallation(.development, support: support, bundleID: id)
        let other = LocalInstallation(.development, support: support, bundleID: prefix + UUID().uuidString)
        let dev = LocalInstallation(.development, support: support)
        let prod = LocalInstallation(.production, support: support)
        #expect(first.root == again.root && first.keychainService == again.keychainService)
        #expect(first.keychainService == id + ".local-service")
        #expect(LocalInstallation(.production, support: support, bundleID: id).root == prod.root)
        #expect(LocalInstallation(.development, support: support, bundleID: prefix + "../").root == dev.root)
        for installation in [dev, prod, other] {
            #expect(first.keychainService != installation.keychainService)
            #expect(first.profile != installation.profile)
            #expect(first.settings != installation.settings)
            #expect(first.drafts != installation.drafts)
        }
    }

    @MainActor @Test func independentMenusAndDefaults() throws {
        _ = NSApplication.shared
        let app = LiveApplication()
        let previous = NSApp.windowsMenu
        defer { NSApp.windowsMenu = previous }
        for bar in [app.setupMenus(), Application().makeMenus()] {
            let menu = try #require(bar.items.first?.submenu)
            #expect(menu.title == AppEdition.current.name)
            #expect(menu.items.contains { $0.title == "Quit \(AppEdition.current.name)" })
            #expect(menu.items.contains { $0.title == "Hide \(AppEdition.current.name)" })
        }
        let prefix = UUID().uuidString
        let prodDomain = prefix + AppEdition.production.rawValue
        let devDomain = prefix + AppEdition.development.rawValue
        let prod = try #require(UserDefaults(suiteName: prodDomain))
        let dev = try #require(UserDefaults(suiteName: devDomain))
        defer {
            prod.removePersistentDomain(forName: prodDomain)
            dev.removePersistentDomain(forName: devDomain)
        }
        DisplayPreferences(defaults: prod).showTimestamps = false
        DisplayPreferences(defaults: dev).panelAnimations = false
        let old = DisplayPreferences(defaults: UserDefaults(suiteName: prodDomain))
        let new = DisplayPreferences(defaults: UserDefaults(suiteName: devDomain))
        #expect(!old.showTimestamps && old.panelAnimations)
        #expect(new.showTimestamps && !new.panelAnimations)
    }

    @Test func bothInstallationsRestoreTheirOwnSelectionsAndDraftsForTheSameScope() async throws {
        let fixture = try SetupFixture()
        defer { fixture.remove() }
        let prod = LocalInstallation(.production, support: fixture.root)
        let dev = LocalInstallation(.development, support: fixture.root)
        let codex = try fixture.selection(.codex)
        let claude = try fixture.selection(.claude)
        let scope = DraftScope(deviceID: "same", clientID: "same", projectID: "same", accountID: "same")
        let window = SavedWindow(selected: "original", fresh: .init(text: "Production draft"))
        let other = SavedWindow(id: window.id, selected: "development", fresh: .init(text: "Dev draft"))

        for (installation, selection, sample) in [(prod, codex, window), (dev, claude, other)] {
            let setup = LocalSetup(settingsURL: installation.settings)
            #expect(try setup.saved() == nil)
            let drafts = DraftStore(directory: installation.drafts)
            #expect(try await drafts.load(scope).isEmpty)
            _ = try await setup.connect(selection, using: SetupPeer(selection))
            try await drafts.save([sample], for: scope)
            try await drafts.flush()
        }
        #expect(try LocalSetup(settingsURL: prod.settings).saved() == codex)
        #expect(try LocalSetup(settingsURL: dev.settings).saved() == claude)
        #expect(try await DraftStore(directory: prod.drafts).load(scope) == [window])
        #expect(try await DraftStore(directory: dev.drafts).load(scope) == [other])
    }

    @Test(.enabled(if: ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"] != nil))
    func simultaneousBundledHelpersReconnectAndRestartIndependently() async throws {
        let helper = try #require(ProcessInfo.processInfo.environment["LIL_CODE_TEST_HELPER"])
        let folder = try serviceTestDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let prod = LocalInstallation(.production, support: folder)
        let dev = LocalInstallation(.development, support: folder)
        let prodCredentials = MemoryServiceCredentials()
        let devCredentials = MemoryServiceCredentials()
        func client(_ installation: LocalInstallation, _ store: MemoryServiceCredentials) -> LocalService {
            LocalService(
                helperURL: URL(fileURLWithPath: helper), profileURL: installation.profile, credentials: store)
        }
        let original = client(prod, prodCredentials)
        let development = client(dev, devCredentials)
        let reopened = client(dev, devCredentials)
        do {
            async let a = original.session()
            async let b = development.session()
            let (first, second) = try await (a, b)
            let p = first.endpoint
            let d = second.endpoint
            let productionID = try #require(p.instanceID)
            let devID = try #require(d.instanceID)
            #expect(p.started && d.started)
            let isolated =
                p.url != d.url && p.deviceID != d.deviceID && productionID != devID
                && first.clientID != second.clientID && first.token != second.token
            #expect(isolated)
            await #expect(throws: ServiceFailure.changed) { try await development.stop(instanceID: productionID) }
            await #expect(throws: ServiceFailure.changed) { try await original.stop(instanceID: devID) }

            #expect(try await reopened.ensure().sameInstance(as: d))
            try await reopened.stop(instanceID: devID)
            let restarted = try await reopened.ensure()
            let nextID = try #require(restarted.instanceID)
            #expect(nextID != devID && restarted.deviceID == d.deviceID)
            let existing = try await client(prod, prodCredentials).ensure()
            #expect(!existing.started && existing.sameInstance(as: p))
            try await original.stop(instanceID: productionID)
            #expect(try await reopened.ensure().sameInstance(as: restarted))
            try await reopened.stop(instanceID: nextID)
        } catch {
            for service in [reopened, development, original] {
                if case .ready(let current) = try? await service.discover(), let id = current.instanceID {
                    try? await service.stop(instanceID: id)
                }
            }
            throw error
        }
    }
}
