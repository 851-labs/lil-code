import AppKit
import LilCodeClient

@MainActor
package final class LocalSetupPanel: NSObject, NSWindowDelegate {
    package let window: NSWindow
    let form = LocalSetupForm()
    private var state: LocalSetupState
    private let onLoadAccounts: @MainActor (ServiceLaunch) -> Void
    private let onConnect: @MainActor (LocalSelection) -> Void
    private let onCancel: @MainActor () -> Void
    private var closed = false
    private(set) var accountSheet: CodexAccountSheet?
    var onAddAccount: @MainActor (ServiceLaunch) -> Void = { _ in }
    private var onStop: (@MainActor () -> Void)?
    private var stopping = false {
        didSet {
            form.cancel.isEnabled = !stopping
            window.standardWindowButton(.closeButton)?.isEnabled = !stopping
        }
    }
    var presentStop: (NSAlert, NSWindow, @escaping @MainActor (Bool) -> Void) -> Void = { alert, window, reply in
        alert.beginSheetModal(for: window) { reply($0 == .alertSecondButtonReturn) }
    }

    package init(
        detected: [LocalProvider: URL], selection: LocalSelection? = nil,
        onLoadAccounts: @escaping @MainActor (ServiceLaunch) -> Void,
        onConnect: @escaping @MainActor (LocalSelection) -> Void,
        onCancel: @escaping @MainActor () -> Void = {}
    ) {
        state = LocalSetupState(detected: detected, selection: selection)
        self.onLoadAccounts = onLoadAccounts
        self.onConnect = onConnect
        self.onCancel = onCancel
        window = NSWindow(
            contentRect: NSRect(origin: .zero, size: LocalSetupForm.size),
            styleMask: [.titled, .closable], backing: .buffered, defer: false)
        super.init()
        window.title = "Set Up \(AppEdition.current.name)"
        window.isReleasedWhenClosed = false
        window.tabbingMode = .disallowed
        window.autorecalculatesKeyViewLoop = true
        window.contentView = form
        window.initialFirstResponder = form.modes
        window.delegate = self
        form.send = { [weak self] in self?.send($0) }
        form.pick = { [weak self] in self?.pick($0) }
        form.cancel.invoke = { [weak self] in self?.window.performClose(nil) }
        form.stop.invoke = { [weak self] in self?.confirmStop() }
        form.render(state)
        window.center()
    }

    package func show() {
        guard !closed else { return }
        window.makeKeyAndOrderFront(nil)
    }

    package func close() {
        guard !closed else { return }
        closed = true
        accountSheet?.cancel()
        if let sheet = window.attachedSheet { window.endSheet(sheet, returnCode: .cancel) }
        window.close()
    }

    package func windowShouldClose(_ sender: NSWindow) -> Bool { !stopping }

    package func windowWillClose(_ notification: Notification) {
        guard !closed else { return }
        closed = true
        accountSheet?.cancel()
        onCancel()
    }

    package func setBusy(_ message: String) { send(.busy(message)) }
    package func showAccounts(_ accounts: [LocalKeyAccount]) { send(.accounts(accounts)) }
    package func showError(_ message: String) {
        stopping = false
        send(.error(message))
    }

    func offerStop(_ message: String, action: @escaping @MainActor () -> Void) {
        onStop = action
        send(.error(message, canStop: true))
    }

    func beginStop() {
        stopping = true
        setBusy("Saving drafts and checking for active work…")
    }

    func stopped() {
        stopping = false
        send(.stopped)
    }

    private func confirmStop() {
        guard !closed, state.canStop, window.attachedSheet == nil, let action = onStop else { return }
        let alert = NSAlert()
        alert.messageText = "Stop the local server?"
        alert.informativeText =
            "\(AppEdition.current.name) will save your drafts and disconnect all windows using this server. It can stop only while idle. Choose Connect afterward to start the bundled server."
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        alert.addButton(withTitle: "Stop Local Server").hasDestructiveAction = true
        presentStop(alert, window) { [weak self] confirmed in
            guard let self, confirmed, !closed, state.canStop, onStop != nil else { return }
            action()
        }
    }

    func askForKey(name: String, reply: @escaping @MainActor (Data?) -> Void) {
        guard !closed, accountSheet == nil else { return }
        let sheet = CodexAccountSheet(name: name) { [weak self] key in
            guard let self else { return }
            accountSheet = nil
            if !closed { reply(key) }
        }
        accountSheet = sheet
        if window.isVisible { window.beginSheet(sheet.window) }
    }

    private func send(_ action: LocalSetupState.Action) {
        guard !closed else { return }
        let effect = state.apply(action)
        if !state.canStop { onStop = nil }
        form.render(state)
        switch effect {
        case .addAccount(let launch): onAddAccount(launch)
        case .loadAccounts(let launch): onLoadAccounts(launch)
        case .connect(let selection): onConnect(selection)
        case nil: break
        }
    }

    enum Choice: Equatable {
        case project
        case executable(LocalProvider)

        func action(for url: URL) -> LocalSetupState.Action {
            switch self {
            case .project: .project(url)
            case .executable(let provider): .executable(provider, url)
            }
        }
    }

    private func pick(_ choice: Choice) {
        guard !closed, state.progress == nil, window.attachedSheet == nil else { return }
        let picker = NSOpenPanel()
        picker.prompt = "Choose"
        picker.allowsMultipleSelection = false
        picker.canChooseDirectories = choice == .project
        picker.canChooseFiles = choice != .project
        switch choice {
        case .project:
            picker.message = "Choose a project folder you trust."
        case .executable(let provider):
            picker.message = "Choose the native \(provider.title) executable for Apple silicon."
            picker.canCreateDirectories = false
            picker.treatsFilePackagesAsDirectories = true
            picker.showsHiddenFiles = true
        }
        picker.beginSheetModal(for: window) { [weak self] result in
            guard result == .OK, let url = picker.url else { return }
            self?.send(choice.action(for: url))
        }
    }
}
