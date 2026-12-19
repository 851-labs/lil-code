import AppKit

/// Inject the app-only updater. Review, simulation and Pixelbook never instantiate it.
@MainActor package protocol UpdateCommands: AnyObject {
    func start()
    func makeMenuItem() -> NSMenuItem
    func canTerminate() -> Bool
}

@MainActor final class Application: NSObject, NSApplicationDelegate, NSMenuItemValidation, NSWindowDelegate {
    var updates: (any UpdateCommands)?
    let model: ConversationModel
    let preferences: WindowPreferences
    lazy var root = Content(model: model, preferences: preferences)
    lazy var settings = SettingsPresenter(model: model, preferences: preferences)

    init(defaults: UserDefaults? = nil, workspace: MockWorkspace = .shared, grant: String = "sample") {
        model = workspace.makeModel(grant: grant)
        preferences = WindowPreferences(defaults: defaults)
        super.init()
    }
    private(set) var window: NSWindow!

    func applicationDidFinishLaunching(_ notification: Notification) {
        updates?.start()
        let screen = NSScreen.main?.visibleFrame.size ?? CGSize(width: 1440, height: 900)
        let size = CGSize(width: min(1240, screen.width - 60), height: min(860, screen.height - 50))
        prepare(size: size)
        NSApp.mainMenu = makeMenus()
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
        window.makeFirstResponder(root.composer.editor)
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        updates?.canTerminate() == false ? .terminateCancel : .terminateNow
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        sender !== window || updates?.canTerminate() != false
    }

    func prepare(size: CGSize) {
        window = makeWindow(content: root, size: size)
        window.delegate = self
        model.observeUpdates()
        root.openSettings = { [weak self] page in self?.presentSettings(page) }
        root.onModelChange = { [weak self] in self?.settings.content.refresh() }
    }

    func windowWillClose(_ notification: Notification) {
        if (notification.object as? NSWindow) === window {
            model.closeUpdates()
            root.motion.finish()
            settings.close()
        }
    }

    private func presentSettings(_ page: SettingsSection? = nil) {
        root.palette.dismiss()
        settings.open(page, from: window)
    }

    func makeMenus() -> NSMenu {
        let bar = NSMenu()
        func menu(_ name: String) -> NSMenu {
            let item = NSMenuItem()
            item.submenu = NSMenu(title: name)
            bar.addItem(item)
            return item.submenu!
        }
        let app = menu("Lil Code")
        app.bind(.settings, #selector(showSettings), target: self)
        if let updates { app.addItem(updates.makeMenuItem()) }
        app.addItem(.separator())
        app.bind(.hide, #selector(NSApplication.hide(_:)), title: "Hide Lil Code")
        app.addItem(.separator())
        app.bind(.quit, #selector(NSApplication.terminate(_:)), title: "Quit Lil Code")
        let thread = menu("Thread")
        thread.bind(.newThread, #selector(newThread), target: self)
        let projects = NSMenuItem()
        let choose = NSMenu(title: Shortcut.newInProject.definition.title)
        projects.submenu = choose
        for (i, project) in model.projects.enumerated() {
            choose.bind(.newInProject, #selector(newInProject(_:)), target: self, title: project, index: i)
        }
        thread.addItem(projects)
        thread.addItem(.separator())
        thread.bind(.send, #selector(send), target: self)
        thread.bind(.review, #selector(reviewRequest), target: self)
        thread.addItem(withTitle: "Allow Once", action: #selector(allow), keyEquivalent: "").target = self
        thread.addItem(withTitle: "Decline", action: #selector(decline), keyEquivalent: "").target = self
        thread.bind(.stop, #selector(stop), target: self)
        thread.addItem(.separator())
        thread.bind(.close, #selector(NSWindow.performClose(_:)))
        menu("Edit").bindEditing()
        let view = menu("View")
        view.bind(.sidebar, #selector(toggleSidebar), target: self)
        view.bind(.inspector, #selector(toggleChanges), target: self)
        view.bind(.palette, #selector(commandPalette), target: self)
        let go = menu("Go")
        go.bind(.back, #selector(goBack), target: self)
        go.bind(.forward, #selector(goForward), target: self)
        go.addItem(.separator())
        go.bind(.previousItem, #selector(previousThread), target: self)
        go.bind(.nextItem, #selector(nextThread), target: self)
        go.addItem(.separator())
        for i in Shortcut.selectItem.definition.keys.indices {
            go.bind(
                .selectItem, #selector(selectThread(_:)), target: self, title: "Thread " + String(i + 1), index: i)
        }
        let windows = menu("Window")
        windows.bind(.minimize, #selector(NSWindow.performMiniaturize(_:)))
        windows.addItem(withTitle: "Zoom", action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        NSApp.windowsMenu = windows
        return bar
    }

    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        if menuItem.action == #selector(showSettings) { return true }
        guard settings.window?.isKeyWindow != true else { return false }
        if menuItem.action == #selector(commandPalette) { return true }
        guard root.palette.isHidden else { return false }
        switch menuItem.action {
        case #selector(goBack): return root.history.canGoBack
        case #selector(goForward): return root.history.canGoForward
        case #selector(previousThread), #selector(nextThread): return !root.sidebar.visibleThreads.isEmpty
        case #selector(selectThread(_:)):
            let ids = root.sidebar.visibleThreads
            guard ids.indices.contains(menuItem.tag) else {
                menuItem.title = "Thread " + String(menuItem.tag + 1)
                menuItem.state = .off
                return false
            }
            let id = ids[menuItem.tag]
            menuItem.title = model.threads.first { $0.id == id }?.title ?? "Thread"
            menuItem.state = model.selected == id ? .on : .off
            return true
        case #selector(send):
            return model.available && (model.current?.phase ?? .idle).canSend
                && !model.draft.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        case #selector(allow), #selector(decline):
            guard case .waiting = model.current?.phase else { return false }
            return menuItem.action == #selector(decline) || model.available
        case #selector(stop):
            return !(model.current?.phase ?? .idle).canSend
        case #selector(reviewRequest):
            guard case .waiting = model.current?.phase else { return false }
            return true
        default:
            return true
        }
    }

    @objc private func allow() { root.transcript.footer.primary.performClick(nil) }
    @objc private func decline() { root.transcript.footer.secondary.performClick(nil) }
    @objc private func toggleChanges() { root.toggleChanges() }
    @objc private func commandPalette() { root.toggleCommands() }
    @objc private func showSettings() { presentSettings() }
    @objc private func goBack() { root.navigate(-1) }
    @objc private func goForward() { root.navigate(1) }
    @objc private func selectThread(_ sender: NSMenuItem) {
        let ids = root.sidebar.visibleThreads
        if ids.indices.contains(sender.tag) { model.perform(.select(ids[sender.tag])) }
    }
    @objc private func previousThread() { root.sidebar.advance(-1) }
    @objc private func nextThread() { root.sidebar.advance(1) }
    @objc private func newInProject(_ sender: NSMenuItem) { root.startDraft(in: sender.title) }
    @objc private func newThread() { root.startDraft() }
    @objc private func send() { if root.palette.isHidden { root.composer.send() } }
    @objc private func reviewRequest() {
        root.transcript.focusReview()
    }
    @objc private func stop() { model.perform(.stop) }
    @objc private func toggleSidebar() { root.toggleSidebar() }
}
