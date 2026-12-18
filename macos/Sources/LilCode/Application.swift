import AppKit

@MainActor final class Application: NSObject, NSApplicationDelegate, NSMenuItemValidation, NSWindowDelegate {
    let model = ConversationModel(client: MockClient())
    let preferences: WindowPreferences
    lazy var root = Content(model: model, preferences: preferences)
    lazy var settings = SettingsPresenter(model: model, preferences: preferences)

    init(defaults: UserDefaults? = nil) {
        preferences = WindowPreferences(defaults: defaults)
        super.init()
    }
    private(set) var window: NSWindow!

    func applicationDidFinishLaunching(_ notification: Notification) {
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

    func prepare(size: CGSize) {
        window = makeWindow(content: root, size: size)
        window.delegate = self
        root.openSettings = { [weak self] page in self?.presentSettings(page) }
        root.onModelChange = { [weak self] in self?.settings.content.refresh() }
    }

    func windowWillClose(_ notification: Notification) {
        if (notification.object as? NSWindow) === window {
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
        app.addItem(withTitle: "Settings…", action: #selector(showSettings), keyEquivalent: ".").target = self
        let alias = app.addItem(withTitle: "Settings…", action: #selector(showSettings), keyEquivalent: ",")
        alias.isHidden = true
        alias.allowsKeyEquivalentWhenHidden = true
        alias.target = self
        app.addItem(.separator())
        app.addItem(withTitle: "Hide Lil Code", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        app.addItem(.separator())
        app.addItem(withTitle: "Quit Lil Code", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let thread = menu("Thread")
        thread.addItem(withTitle: "New Thread", action: #selector(newThread), keyEquivalent: "n").target = self
        thread.addItem(withTitle: "Send", action: #selector(send), keyEquivalent: "\r").target = self
        thread.addItem(withTitle: "Review Request", action: #selector(reviewRequest), keyEquivalent: "r").target =
            self
        thread.items.last?.keyEquivalentModifierMask = [.command, .shift]
        thread.addItem(withTitle: "Allow Once", action: #selector(allow), keyEquivalent: "").target = self
        thread.addItem(withTitle: "Decline", action: #selector(decline), keyEquivalent: "").target = self
        thread.addItem(withTitle: "Stop", action: #selector(stop), keyEquivalent: ".").target = self
        thread.items.last?.keyEquivalentModifierMask = [.command, .control]
        thread.addItem(.separator())
        thread.addItem(withTitle: "Previous Thread", action: #selector(previousThread), keyEquivalent: "[")
            .target = self
        thread.addItem(withTitle: "Next Thread", action: #selector(nextThread), keyEquivalent: "]").target = self
        let projects = NSMenuItem()
        let choose = NSMenu(title: "New Thread in Project")
        projects.submenu = choose
        for (i, project) in model.projects.enumerated() {
            let item = choose.addItem(
                withTitle: project, action: #selector(newInProject(_:)), keyEquivalent: i < 9 ? String(i + 1) : "")
            item.target = self
            item.keyEquivalentModifierMask = [.command, .option]
        }
        thread.addItem(projects)
        thread.addItem(.separator())
        thread.addItem(withTitle: "Close Window", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        let edit = menu("Edit")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
        edit.addItem(.separator())
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        let view = menu("View")
        view.addItem(withTitle: "Toggle Sidebar", action: #selector(toggleSidebar), keyEquivalent: "s").target =
            self
        view.items.last?.keyEquivalentModifierMask = [.command, .control]
        view.addItem(withTitle: "Toggle Inspector", action: #selector(toggleChanges), keyEquivalent: "d").target =
            self
        view.items.last?.keyEquivalentModifierMask = [.command, .shift]
        view.addItem(withTitle: "Command Palette…", action: #selector(commandPalette), keyEquivalent: "k").target =
            self
        let windows = menu("Window")
        windows.addItem(
            withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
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
    @objc private func previousThread() { root.sidebar.advance(-1) }
    @objc private func nextThread() { root.sidebar.advance(1) }
    @objc private func newInProject(_ sender: NSMenuItem) { startDraft(sender.title) }
    @objc private func newThread() { startDraft(model.project) }
    private func startDraft(_ project: String) {
        root.palette.dismiss()
        model.perform(.new(project))
        window.makeFirstResponder(root.composer.editor)
    }
    @objc private func send() { if root.palette.isHidden { root.composer.send() } }
    @objc private func reviewRequest() {
        root.transcript.focusReview()
    }
    @objc private func stop() { model.perform(.stop) }
    @objc private func toggleSidebar() { root.toggleSidebar() }
}
