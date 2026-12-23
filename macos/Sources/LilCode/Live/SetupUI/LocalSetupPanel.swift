import AppKit
import LilCodeClient
import LilCodeUI

private final class SetupWindow: NSWindow {
    var escape: () -> Void = {}
    override var canBecomeKey: Bool { !ignoresMouseEvents && super.canBecomeKey }
    override var canBecomeMain: Bool { !ignoresMouseEvents && super.canBecomeMain }

    override func cancelOperation(_ sender: Any?) {
        if !ignoresMouseEvents, attachedSheet == nil { escape() }
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard !ignoresMouseEvents else { return false }
        guard attachedSheet == nil else { return super.performKeyEquivalent(with: event) }
        let modifiers = event.modifierFlags.intersection([.command, .option, .control, .shift])
        switch (event.charactersIgnoringModifiers, modifiers) {
        case ("\u{1b}", []):
            if !event.isARepeat { escape() }
        case ("w", .command):
            if !event.isARepeat { performClose(nil) }
        default:
            return super.performKeyEquivalent(with: event)
        }
        return true
    }
}

@MainActor
package final class LocalSetupPanel: NSObject, NSWindowDelegate {
    package let window: NSWindow
    package private(set) lazy var welcome = WelcomeView()
    let showsWelcome: Bool
    private(set) lazy var form: LocalSetupForm = {
        let form = LocalSetupForm()
        form.send = { [weak self] in self?.send($0) }
        form.pick = { [weak self] in self?.pick($0) }
        form.stop.invoke = { [weak self] in self?.confirmStop() }
        return form
    }()
    private var state: LocalSetupState
    var provider: LocalProvider { state.provider }
    private let detectProviders: @Sendable () -> [LocalProvider: URL]
    private let onLoadAccounts: @MainActor (ServiceLaunch) -> Void
    private let onConnect: @MainActor (LocalSelection) -> Void
    private let onCancel: @MainActor () -> Void
    private var closed = false
    private var departure: UUID?
    private(set) var accountSheet: KeyAccountSheet?
    var shouldDismiss: @MainActor () -> Bool = { true }
    var onAddAccount: @MainActor (ServiceLaunch) -> Void = { _ in }
    var onSignIn: @MainActor (LocalSelection) -> Void = { _ in }
    var onCancelSignIn: @MainActor () -> Void = {}
    var openInstallationGuide: @MainActor (URL) -> Bool = { NSWorkspace.shared.open($0) }
    private var onStop: (@MainActor () -> Void)?
    private var stopID: UUID?
    enum KeychainAction: String {
        case connect = "Retry"
        case load = "Reload Accounts"
        case add = "Add Account"
    }
    private var keychainRetry: (action: KeychainAction, credentials: PreviewCredentials)?
    private var stopping = false {
        didSet { window.standardWindowButton(.closeButton)?.isEnabled = !stopping }
    }
    var presentStop: (NSAlert, NSWindow, @escaping @MainActor (Bool) -> Void) -> Void = { alert, window, reply in
        alert.beginSheetModal(for: window) { reply($0 == .alertSecondButtonReturn) }
    }

    package init(
        detected: [LocalProvider: URL], selection: LocalSelection? = nil,
        onGetStarted: (@MainActor () -> Void)? = nil,
        detectProviders: @escaping @Sendable () -> [LocalProvider: URL] = { LocalSetup().detect() },
        onLoadAccounts: @escaping @MainActor (ServiceLaunch) -> Void,
        onConnect: @escaping @MainActor (LocalSelection) -> Void,
        onCancel: @escaping @MainActor () -> Void = {}
    ) {
        showsWelcome = onGetStarted != nil
        state = LocalSetupState(detected: detected, selection: selection)
        self.detectProviders = detectProviders
        self.onLoadAccounts = onLoadAccounts
        self.onConnect = onConnect
        self.onCancel = onCancel
        let panel = SetupWindow(
            contentRect: NSRect(
                origin: .zero, size: showsWelcome ? WelcomeView.size : NSSize(width: 500, height: 500)),
            styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
        window = panel
        super.init()
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isMovableByWindowBackground = true
        window.isOpaque = false
        window.backgroundColor = .clear
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.tabbingMode = .disallowed
        window.autorecalculatesKeyViewLoop = true
        window.delegate = self
        panel.escape = { [weak self] in self?.escape() }
        if let onGetStarted {
            welcome.onGetStarted = onGetStarted
            welcome.start.keyEquivalent = "\r"
        }
        render()
        window.center()
    }

    package func show(in parent: NSWindow? = nil) {
        guard !closed else { return }
        restoreWindow()
        if let parent, !showsWelcome {
            if window.sheetParent == nil { parent.beginSheet(window) }
        } else {
            window.makeKeyAndOrderFront(nil)
        }
        if showsWelcome { welcome.animateIn() }
    }

    /// The editor already owns the keyboard. Keep the departing welcome
    /// directly over that window without raising it above other apps.
    func depart(
        over editor: NSWindow, reduceMotion: Bool = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    ) {
        guard !closed, departure == nil else { return }
        let id = UUID()
        departure = id
        window.ignoresMouseEvents = true
        guard !reduceMotion, window.isVisible, editor.isVisible,
            NSApp.keyWindow == nil || NSApp.keyWindow === editor
        else {
            close()
            return
        }
        window.order(.above, relativeTo: editor.windowNumber)
        for name in Self.endDeparture {
            NotificationCenter.default.addObserver(
                self, selector: #selector(finishDeparture), name: name, object: editor)
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.18
            context.timingFunction = CAMediaTimingFunction(controlPoints: 0.55, 0, 0.9, 0.3)
            window.animator().alphaValue = 0
        } completionHandler: { [self] in
            Task { @MainActor [self] in
                guard departure == id else { return }
                finishDeparture()
                close()
            }
        }
    }

    private static let endDeparture = [
        NSWindow.didResignKeyNotification, NSWindow.willMiniaturizeNotification, NSWindow.willCloseNotification,
    ]

    private func stopObservingEditor() {
        for name in Self.endDeparture {
            NotificationCenter.default.removeObserver(self, name: name, object: nil)
        }
    }

    @objc private func finishDeparture() {
        stopObservingEditor()
        window.orderOut(nil)
    }

    private func restoreWindow() {
        guard departure != nil else { return }
        departure = nil
        stopObservingEditor()
        window.ignoresMouseEvents = false
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0
            window.animator().alphaValue = 1
        }
    }

    private func escape() {
        guard !closed, !stopping else { return }
        if state.signingIn {
            send(.cancelSignIn)
        } else if !showsWelcome, state.progress == nil {
            send(.back)
        } else {
            window.performClose(nil)
        }
    }

    package func close() {
        guard !closed else { return }
        closed = true
        departure = nil
        stopObservingEditor()
        accountSheet?.cancel()
        if let sheet = window.attachedSheet { window.endSheet(sheet, returnCode: .cancel) }
        window.sheetParent?.endSheet(window)
        window.close()
    }

    package func windowShouldClose(_ sender: NSWindow) -> Bool { !stopping && shouldDismiss() }

    package func windowWillClose(_ notification: Notification) {
        guard !closed else { return }
        closed = true
        departure = nil
        stopObservingEditor()
        accountSheet?.cancel()
        onCancel()
    }

    package func setBusy(_ message: String) { send(.busy(message)) }
    func finishedSignIn() { send(.finishedSignIn) }
    package func showAccounts(_ accounts: [LocalKeyAccount]) { send(.accounts(accounts)) }
    package func showError(
        _ message: String, missingTool: LocalProvider? = nil, signIn: LocalProvider? = nil
    ) {
        stopping = false
        send(.error(message, missingTool: missingTool, signIn: signIn))
    }

    func offerKeychainAccess(_ action: KeychainAction, using credentials: PreviewCredentials) {
        let step = action == .connect && state.usesAPI ? "Confirm API billing again, then choose" : "Choose"
        showError("\(step) \(action.rawValue) to ask macOS for access to one Keychain item.")
        keychainRetry = (action, credentials)
    }

    func offerStop(_ message: String, action: @escaping @MainActor () -> Void) {
        onStop = action
        stopID = UUID()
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
        guard !closed, state.canStop, window.attachedSheet == nil, let id = stopID else { return }
        let alert = NSAlert()
        alert.messageText = "Stop the local server?"
        alert.informativeText =
            "\(AppEdition.current.name) will save your drafts and disconnect all windows using this server. It can stop only while idle. Choose Connect afterward to start the bundled server."
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        alert.addButton(withTitle: "Stop Local Server").hasDestructiveAction = true
        presentStop(alert, window) { [weak self] confirmed in
            guard let self, confirmed, !closed, state.canStop, stopID == id else { return }
            onStop?()
        }
    }

    func askForKey(name: String, reply: @escaping @MainActor (Data?) -> Void) {
        guard !closed, accountSheet == nil else { return }
        let sheet = KeyAccountSheet(provider: state.provider, name: name) { [weak self] key in
            guard let self else { return }
            accountSheet = nil
            if !closed { reply(key) }
        }
        accountSheet = sheet
        if window.isVisible { window.beginSheet(sheet.window) }
    }

    private func render() {
        let previous = window.contentView
        let target: NSView = showsWelcome ? welcome : form
        let changed = previous !== target
        if changed { window.contentView = target }
        window.title = showsWelcome ? "Welcome to \(AppEdition.current.name)" : "Settings – Accounts"
        if !showsWelcome { form.render(state) }
        if changed || ((state.progress == nil || state.canCancelSignIn) && window.firstResponder === window) {
            let first: NSView = showsWelcome ? welcome.start : form.initialFirstResponder
            window.initialFirstResponder = first
            window.makeFirstResponder(first)
        }
        if changed { target.fadeIn() }
    }

    private func send(_ action: LocalSetupState.Action) {
        guard !closed, !showsWelcome else { return }
        if case .back = action, state.progress == nil && !state.needsSignIn {
            window.performClose(nil)
            return
        }
        if case .error = action { restoreWindow() }
        let retry = keychainRetry
        // A failed API connection clears billing consent. Checking it again
        // keeps the offer, but a change of account, model or provider cancels it.
        switch action {
        case .allow: break
        default: keychainRetry = nil
        }
        let effect = state.apply(action)
        if !state.canStop {
            onStop = nil
            stopID = nil
        }
        render()
        func request(_ button: KeychainAction, _ submit: () -> Void) {
            if let retry, retry.action == button {
                retry.credentials.withApproval(submit)
            } else {
                submit()
            }
        }
        switch effect {
        case .detect(let provider):
            Task { [weak self, detectProviders] in
                let url = await Task.detached { detectProviders()[provider] }.value
                self?.send(.found(provider, url))
            }
        case .signIn(let selection): onSignIn(selection)
        case .cancelSignIn: onCancelSignIn()
        case .installGuide(let provider):
            let page =
                switch provider {
                case .codex: "https://learn.chatgpt.com/docs/codex/cli"
                case .claude: "https://code.claude.com/docs/en/quickstart"
                case .opencode: "https://opencode.ai/docs/"
                }
            guard let url = URL(string: page), openInstallationGuide(url) else {
                showError("Couldn’t open the installation guide. Check your default browser and try again.")
                return
            }
        case .addAccount(let launch): request(.add) { onAddAccount(launch) }
        case .loadAccounts(let launch): request(.load) { onLoadAccounts(launch) }
        case .connect(let selection): request(.connect) { onConnect(selection) }
        case nil: break
        }
    }

    private func pick(_ provider: LocalProvider) {
        guard !closed, !showsWelcome, state.progress == nil, window.attachedSheet == nil else { return }
        let picker = NSOpenPanel()
        picker.prompt = "Choose"
        picker.allowsMultipleSelection = false
        picker.canChooseDirectories = false
        picker.canChooseFiles = true
        picker.message = "Choose the native \(provider.title) executable for Apple silicon."
        picker.canCreateDirectories = false
        picker.treatsFilePackagesAsDirectories = true
        picker.showsHiddenFiles = true
        picker.beginSheetModal(for: window) { [weak self] result in
            guard result == .OK, let url = picker.url else { return }
            self?.send(.executable(provider, url))
        }
    }
}
