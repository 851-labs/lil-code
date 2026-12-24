import AppKit
import LilCodeUI

private final class SetupWindow: NSWindow {
    var escape: () -> Void = {}
    override var canBecomeKey: Bool { !ignoresMouseEvents && super.canBecomeKey }
    override var canBecomeMain: Bool { !ignoresMouseEvents && super.canBecomeMain }

    override func cancelOperation(_ sender: Any?) {
        if !ignoresMouseEvents, attachedSheet == nil { escape() }
    }

    override func performClose(_ sender: Any?) {
        guard let parent = sheetParent else {
            super.performClose(sender)
            return
        }
        // AppKit disables the close button on a sheet. End the sheet before
        // closing so windowWillClose delivers the usual cancellation once.
        guard !ignoresMouseEvents, attachedSheet == nil, delegate?.windowShouldClose?(self) != false else {
            return
        }
        parent.endSheet(self, returnCode: .cancel)
        close()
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
package final class AccountSetupPanel: NSObject, NSWindowDelegate {
    package let window: NSWindow
    package private(set) lazy var welcome = WelcomeView()
    package var showsWelcome: Bool { model == nil }
    package var isSigningIn: Bool { model?.state.signingIn == true }
    let model: AccountSetupModel?
    var provider: LocalProvider? { model?.state.provider }
    private(set) lazy var form: AccountSetupForm = {
        let form = AccountSetupForm(
            send: { [weak model] in model?.send($0) }, pick: { [weak self] in self?.pick($0) })
        form.connect.keyEquivalent = "\r"
        form.stop.invoke = { [weak self] in self?.confirmStop() }
        return form
    }()
    private let onCancel: @MainActor () -> Void
    private var closed = false
    private var departure: UUID?
    private(set) var accountSheet: KeyAccountSheet?
    var shouldDismiss: @MainActor () -> Bool = { true }
    private var onStop: (@MainActor () -> Void)?
    private var stopID: UUID?
    private var stopping = false {
        didSet { window.standardWindowButton(.closeButton)?.isEnabled = !stopping }
    }
    var presentStop: (NSAlert, NSWindow, @escaping @MainActor (Bool) -> Void) -> Void = { alert, window, reply in
        alert.beginSheetModal(for: window) { reply($0 == .alertSecondButtonReturn) }
    }

    package convenience init(model: AccountSetupModel, onCancel: @escaping @MainActor () -> Void = {}) {
        self.init(model: model, onGetStarted: nil, onCancel: onCancel)
    }

    package convenience init(
        onGetStarted: @escaping @MainActor () -> Void, onCancel: @escaping @MainActor () -> Void = {}
    ) {
        self.init(model: nil, onGetStarted: onGetStarted, onCancel: onCancel)
    }

    private init(
        model: AccountSetupModel?, onGetStarted: (@MainActor () -> Void)?,
        onCancel: @escaping @MainActor () -> Void
    ) {
        self.model = model
        self.onCancel = onCancel
        let panel = SetupWindow(
            contentRect: NSRect(
                origin: .zero, size: model == nil ? WelcomeView.size : NSSize(width: 500, height: 500)),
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
        model?.changed = { [weak self] in self?.render() }
        model?.dismiss = { [weak self] in self?.window.performClose(nil) }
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
    package func depart(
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
        if let model, model.state.signingIn {
            model.send(.cancelSignIn)
        } else if let model, model.state.progress == nil {
            model.send(.back)
        } else {
            window.performClose(nil)
        }
    }

    package func close() {
        guard !closed else { return }
        closed = true
        model?.close()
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
        model?.close()
        departure = nil
        stopObservingEditor()
        accountSheet?.cancel()
        onCancel()
    }

    package func requireSignIn(_ provider: LocalProvider) { model?.send(.signInRequired(provider)) }
    package func setBusy(_ message: String) { model?.send(.busy(message)) }
    package func showAccounts(_ accounts: [LocalKeyAccount]) { model?.send(.accounts(accounts)) }

    package func showError(
        _ message: String, missingTool: LocalProvider? = nil, signIn: LocalProvider? = nil
    ) {
        guard !closed else { return }
        stopping = false
        restoreWindow()
        model?.send(.error(message, missingTool: missingTool, signIn: signIn))
    }

    package func offerStop(_ message: String, action: @escaping @MainActor () -> Void) {
        onStop = action
        stopID = UUID()
        model?.send(.error(message, canStop: true))
    }

    package func beginStop() {
        stopping = true
        setBusy("Saving drafts and checking for active work…")
    }

    package func stopped() {
        stopping = false
        model?.send(.stopped)
    }

    private func confirmStop() {
        guard !closed, model?.state.canStop == true, window.attachedSheet == nil, let id = stopID else { return }
        let alert = NSAlert()
        alert.messageText = "Stop the local server?"
        alert.informativeText =
            "\(AppEdition.current.name) will save your drafts and disconnect all windows using this server. It can stop only while idle. Choose Connect afterward to start the bundled server."
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        alert.addButton(withTitle: "Stop Local Server").hasDestructiveAction = true
        presentStop(alert, window) { [weak self] confirmed in
            guard let self, confirmed, !closed, model?.state.canStop == true, stopID == id else { return }
            onStop?()
        }
    }

    package func askForKey(name: String, reply: @escaping @MainActor (Data?) -> Void) {
        guard !closed, let model, accountSheet == nil else { return }
        let sheet = KeyAccountSheet(provider: model.state.provider, name: name) { [weak self] key in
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
        if let state = model?.state {
            if !state.canStop {
                onStop = nil
                stopID = nil
            }
            form.render(state)
        }
        let canFocus = model?.state.progress == nil || model?.state.canCancelSignIn == true
        if changed || (canFocus && window.firstResponder === window) {
            let first: NSView = showsWelcome ? welcome.start : form.initialFirstResponder
            window.initialFirstResponder = first
            window.makeFirstResponder(first)
        }
        if changed { target.fadeIn() }
    }

    private func pick(_ provider: LocalProvider) {
        guard !closed, let model, model.state.progress == nil, window.attachedSheet == nil else { return }
        let picker = NSOpenPanel()
        picker.prompt = "Choose"
        picker.allowsMultipleSelection = false
        picker.canChooseDirectories = false
        picker.canChooseFiles = true
        picker.message = "Choose the native \(provider.title) executable for Apple silicon."
        picker.canCreateDirectories = false
        picker.treatsFilePackagesAsDirectories = true
        picker.showsHiddenFiles = true
        picker.beginSheetModal(for: window) { [weak model] result in
            guard result == .OK, let url = picker.url else { return }
            model?.send(.executable(provider, url))
        }
    }
}
