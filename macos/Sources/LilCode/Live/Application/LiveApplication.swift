import AppKit
import Dependencies
import LilCodeClient
import LilCodeSDK

/// One app owner, one service controller per launch configuration and one
/// subscription per authorized scope. Views receive only presentation values.
@MainActor package final class LiveApplication: NSObject, NSApplicationDelegate {
    @Dependency(\.continuousClock) var clock
    let setup: LocalSetup
    let installation: LocalInstallation?
    var detectProviders: @Sendable () -> [LocalProvider: URL]
    let store: DraftStore
    let safety = InstallSafety()
    let makeService: (ServiceLaunch) -> LocalService
    var service: LocalService?
    var catalog = WorkspaceCatalog()
    var sidebarUpdates: Task<Void, Never>?
    var sidebarReader: SidebarReader?
    let sidebarChanges = SidebarChanges()
    var switching: [UUID: Task<Void, Never>] = [:]
    var chooseProject: @MainActor (NSWindow) async -> URL? = ProjectPicker.choose
    var updates: (any UpdateCommands)?
    var windows: [UUID: LiveWindow] = [:]
    var savedEditors: [DraftScope: Set<UUID>] = [:]
    var panel: AccountSetupPanel?
    var draftWindows: [UUID: FirstDraft] = [:]
    var repairs: [UUID: LocalSelection] = [:]
    var signingIn: [UUID: Task<Void, Never>] = [:]
    var setupWindowID: UUID?
    var discovery: Task<Void, Never>?
    private let defaults: UserDefaults?
    let displayPreferences: DisplayPreferences
    var didGetStarted: Bool {
        didSet { defaults?.set(didGetStarted, forKey: "didGetStarted") }
    }
    var signIn: @Sendable (LocalSelection) async throws -> Void = { try await ProviderSignIn.run($0) }
    var opening: Task<Void, Never>?
    var openingID = UUID()
    var reconnecting: [DraftScope: Task<Void, Never>] = [:]
    var closing = Set<UUID>()
    var quitting = false
    var presentWindows = true
    var report: (String) -> Void = { message in
        let alert = NSAlert()
        alert.messageText = "\(AppEdition.current.name) needs your attention"
        alert.informativeText = message
        alert.runModal()
    }

    package override convenience init() {
        let installation = LocalInstallation.current
        self.init(
            setup: .init(), store: .init(), preferences: installation.preferences, installation: installation,
            makeService: { LocalService(launch: $0) })
    }

    init(
        setup: LocalSetup, store: DraftStore, preferences: UserDefaults? = nil,
        installation: LocalInstallation? = nil,
        makeService: @escaping (ServiceLaunch) -> LocalService
    ) {
        defaults = preferences
        displayPreferences = DisplayPreferences(defaults: preferences)
        didGetStarted = preferences?.bool(forKey: "didGetStarted") ?? false
        self.setup = setup
        self.installation = installation
        detectProviders = { setup.detect() }
        self.store = store
        self.makeService = makeService
        super.init()
    }

    package func run(makeUpdates: () -> any UpdateCommands) {
        updates = AppEdition.current.updater(makeUpdates)
        let app = NSApplication.shared
        app.setActivationPolicy(.regular)
        app.delegate = self
        withExtendedLifetime(self) { app.run() }
    }

    package func applicationDidFinishLaunching(_ notification: Notification) {
        updates?.start()
        NSApp.mainMenu = setupMenus()
        presentSetup(restoring: true)
        NSApp.activate()
    }

    package func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag, !quitting && !safety.frozen {
            if let editor = surface(frontID) {
                if presentWindows { editor.window.makeKeyAndOrderFront(nil) }
                editor.focus()
            } else {
                presentSetup(restoring: true)
            }
        }
        return true
    }

    @objc func settings() { presentSetup(restoring: false) }

    func setupMenus() -> NSMenu {
        let bar = NSMenu()
        let app = NSMenu(title: AppEdition.current.name)
        let item = NSMenuItem()
        item.submenu = app
        bar.addItem(item)
        app.bind(.settings, #selector(settings), target: self)
        if let updates { app.addItem(updates.makeMenuItem()) }
        app.addItem(.separator())
        app.addItem(
            withTitle: "Hide \(AppEdition.current.name)", action: #selector(NSApplication.hide(_:)),
            keyEquivalent: "h")
        app.addItem(
            withTitle: "Quit \(AppEdition.current.name)", action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q")
        let edit = NSMenu(title: "Edit")
        let editing = NSMenuItem()
        editing.submenu = edit
        bar.addItem(editing)
        edit.bindEditing()
        return bar
    }

    var readyForReplacement: Bool {
        !quitting && opening == nil && panel == nil && draftWindows.isEmpty && signingIn.isEmpty && closing.isEmpty
            && reconnecting.isEmpty
            && switching.isEmpty && sidebarChanges.task == nil
    }

    package func prepareForInstall() async -> String? {
        guard readyForReplacement else { return "Finish setup or reconnecting before installing." }
        let original = Set(windows.keys)
        return await safety.prepare(windows: Array(windows.values)) { [self] in
            readyForReplacement && original == Set(windows.keys)
        }
    }

    package func installationBlocker() -> String? {
        guard readyForReplacement else { return "Finish setup or reconnecting before installing." }
        return safety.blocker(windows: Array(windows.values))
    }

    package func endInstallationAttempt() {
        guard safety.frozen, !quitting else { return }
        safety.resume(Array(windows.values))
    }

    package func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !quitting, closing.isEmpty, switching.isEmpty, updates?.canTerminate() != false else {
            return .terminateCancel
        }
        if safety.frozen {
            guard installationBlocker() == nil else { return .terminateCancel }
            quitting = true
            return .terminateNow
        }
        guard draftWindows.values.allSatisfy({ $0.mayDiscard(visible: presentWindows) }) else {
            return .terminateCancel
        }
        guard !windows.isEmpty || sidebarChanges.task != nil else { return .terminateNow }
        let all = Array(windows.values)
        if let reason = safety.canPause(all) {
            report(reason)
            return .terminateCancel
        }
        quitting = true
        for window in all { window.locked = true }
        Task { [self] in
            await sidebarChanges.task?.value
            let reason = await safety.saveForQuit(all)
            if let reason {
                for window in all { window.locked = false }
                quitting = false
                report(reason)
            }
            sender.reply(toApplicationShouldTerminate: reason == nil)
        }
        return .terminateLater
    }

    package func applicationWillTerminate(_ notification: Notification) {
        discovery?.cancel()
        sidebarUpdates?.cancel()
        sidebarChanges.clear()
        for task in signingIn.values { task.cancel() }
        panel?.close()
        opening?.cancel()
        for task in reconnecting.values { task.cancel() }
        for task in switching.values { task.cancel() }
        for window in windows.values { window.disconnect() }
        // A resumed server must keep its running turns, approvals and terminals.
    }
}
