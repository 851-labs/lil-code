import AppKit
import LilCodeClient
import Testing

@testable import LilCodeLive

@MainActor struct SignInPanelTests {
    private let codex = URL(filePath: "/Example/bin/codex")
    private let claude = URL(filePath: "/Example/bin/claude")

    private func escape(in window: NSWindow) throws {
        let event = try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: "\u{1b}",
                charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53))
        _ = window.performKeyEquivalent(with: event)
    }

    @Test(arguments: LocalProvider.subscriptions)
    func onlyAnExplicitSignInStartsTheChosenLogin(_ provider: LocalProvider) throws {
        _ = NSApplication.shared
        var signIns = [LocalSelection]()
        var checks = [LocalSelection]()
        var cancels = 0
        let tools: [LocalProvider: URL] = [.codex: codex, .claude: claude]
        let panel = LocalSetupPanel(
            detected: tools, onLoadAccounts: { _ in Issue.record("Unexpected API access") },
            onConnect: { checks.append($0) }, onCancel: { Issue.record("Unexpected dismissal") })
        defer { panel.close() }
        panel.onSignIn = { signIns.append($0) }
        panel.onCancelSignIn = { cancels += 1 }
        let form = panel.form
        form.send(.signIn)
        let choice = provider == .codex ? panel.welcome.codex : panel.welcome.claude
        choice.performClick(nil)
        let selection = try #require(checks.first)
        #expect(selection.provider == provider && selection.isSubscription)
        panel.showError(LocalSetupError.signInRequired(provider).localizedDescription, signIn: provider)
        #expect(panel.window.firstResponder === form.signIn)
        #expect(form.signIn.isEnabled && form.cancelSignIn.isHidden && signIns.isEmpty)
        #expect(form.signIn.accessibilityLabel()?.contains("browser") == true)

        form.signIn.performClick(nil)
        form.send(.signIn)
        panel.setBusy("Finish signing in using your browser.")
        form.send(.connect)
        form.send(.back)
        #expect(signIns == [selection] && checks == [selection] && cancels == 0)
        #expect(form.cancelSignIn.isEnabled && !form.cancelSignIn.isHidden)
        #expect(panel.window.firstResponder === form.cancelSignIn)
        #expect(!form.signIn.isEnabled && !form.copyLogin.isEnabled && !form.connect.isEnabled)
        form.cancelSignIn.performClick(nil)
        try escape(in: panel.window)
        #expect(cancels == 1 && !form.cancelSignIn.isEnabled && !form.connect.isEnabled)
        panel.showError("Sign-in cancelled.", signIn: provider)
        #expect(form.signIn.isEnabled && form.copyLogin.isEnabled && form.connect.isEnabled)
        #expect(form.status.stringValue == "Sign-in cancelled.")
        form.connect.performClick(nil)
        #expect(checks == [selection, selection] && signIns == [selection])

        panel.showError("Try signing in again.", signIn: provider)
        form.signIn.performClick(nil)
        try escape(in: panel.window)
        #expect(cancels == 2)
        panel.showError("Retry when ready.", signIn: provider)
        form.signIn.performClick(nil)
        panel.finishedSignIn()
        form.send(.cancelSignIn)
        #expect(form.cancelSignIn.isHidden && !form.signIn.isEnabled)
        #expect(cancels == 2 && signIns == [selection, selection, selection])
        #expect(!panel.window.isVisible)
    }

    @Test func apiAccountsNeverOfferSubscriptionLogin() {
        _ = NSApplication.shared
        let paid = LocalSelection(provider: .codex, executable: codex, keyAccountID: "paid")
        let panel = LocalSetupPanel(
            detected: [:], selection: paid, onLoadAccounts: { _ in }, onConnect: { _ in })
        defer { panel.close() }
        panel.onSignIn = { _ in Issue.record("Unexpected subscription login") }
        panel.showError("Reload API accounts.", signIn: .codex)
        #expect(panel.form.signIn.isHidden && panel.form.copyLogin.isHidden && !panel.form.accounts.isHidden)
        panel.form.send(.signIn)
    }

    @Test(arguments: LocalProvider.subscriptions)
    func missingToolOpensOnlyAnExplicitOfficialGuide(_ provider: LocalProvider) throws {
        _ = NSApplication.shared
        var opened = [URL]()
        let panel = LocalSetupPanel(
            detected: [:], onLoadAccounts: { _ in Issue.record("Unexpected account load") },
            onConnect: { _ in Issue.record("Unexpected connection") })
        defer { panel.close() }
        panel.openInstallationGuide = {
            opened.append($0)
            return false
        }
        panel.onSignIn = { _ in Issue.record("Unexpected sign-in") }
        let choice = provider == .codex ? panel.welcome.codex : panel.welcome.claude
        choice.performClick(nil)
        let form = panel.form
        #expect(opened.isEmpty && form.installGuide.isEnabled && !form.installGuide.isHidden)
        #expect(form.installGuide.accessibilityLabel()?.contains(provider.title) == true)
        form.send(.signIn)
        form.installGuide.performClick(nil)
        let guide = try #require(opened.first)
        let expected =
            provider == .codex
            ? "https://learn.chatgpt.com/docs/codex/cli" : "https://code.claude.com/docs/en/quickstart"
        #expect(guide.absoluteString == expected)
        #expect(form.status.stringValue.contains("browser") && !form.connect.isEnabled)
        form.send(.executable(provider, provider == .codex ? codex : claude))
        form.send(.installGuide)
        #expect(form.installGuide.isHidden && form.connect.isEnabled && opened.count == 1)
    }

    @Test func departureKeepsTheEditorInteractiveAndNeverCoversAnotherWindow() async throws {
        _ = NSApplication.shared
        let panel = LocalSetupPanel(
            detected: [.codex: codex], onLoadAccounts: { _ in }, onConnect: { _ in })
        let editor = ConnectedWindow(
            state: ConnectedState(
                project: "No project", provider: "Codex", accountID: "first", accountName: "Codex"))
        defer {
            panel.close()
            editor.window.close()
        }
        // Exercise WindowServer ordering below the desktop, without activating
        // this process or putting a test window over the user's applications.
        for window in [editor.window, panel.window] {
            window.level = .init(rawValue: Int(CGWindowLevelForKey(.desktopWindow)) - 1)
            window.orderBack(nil)
        }
        editor.focus()
        let input = try #require(editor.window.firstResponder as? NSTextView)
        panel.depart(over: editor.window, reduceMotion: false)
        let stack = try #require(NSWindow.windowNumbers(options: [.allSpaces]))
        let welcomeIndex = try #require(stack.firstIndex(of: NSNumber(value: panel.window.windowNumber)))
        let editorIndex = try #require(stack.firstIndex(of: NSNumber(value: editor.window.windowNumber)))
        #expect(welcomeIndex < editorIndex)
        #expect(panel.window.ignoresMouseEvents && !panel.window.canBecomeKey && !panel.window.canBecomeMain)
        #expect(editor.window.firstResponder === input)
        input.insertText("A", replacementRange: input.selectedRange())
        #expect(editor.input == "A")
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: editor.window)
        #expect(!panel.window.isVisible)

        panel.showError("Try again.")
        panel.window.orderBack(nil)
        panel.depart(over: editor.window, reduceMotion: false)
        panel.showError("Connection failed.")
        try await Task.sleep(for: .milliseconds(260))
        #expect(panel.window.isVisible && panel.window.canBecomeKey && !panel.window.ignoresMouseEvents)
        #expect(panel.window.alphaValue == 1 && editor.input == "A")

        panel.depart(over: editor.window, reduceMotion: true)
        #expect(!panel.window.isVisible && editor.window.firstResponder === input)
    }

    @Test func handoffAllowsRecoveryAndKeepsDraftDismissalSeparateFromSuccess() throws {
        _ = NSApplication.shared
        var confirmations = 0
        let panel = LocalSetupPanel(
            detected: [.codex: codex], onLoadAccounts: { _ in }, onConnect: { _ in },
            onCancel: { Issue.record("The draft is still open") })
        panel.shouldDismiss = {
            confirmations += 1
            return false
        }
        panel.welcome.codex.performClick(nil)
        let destination = NSWindow()
        destination.isReleasedWhenClosed = false
        defer { destination.close() }
        panel.depart(over: destination)
        #expect(panel.window.ignoresMouseEvents && !panel.window.canBecomeKey)
        try escape(in: panel.window)
        #expect(confirmations == 0)
        panel.showError("Check your connection.")
        #expect(!panel.window.ignoresMouseEvents && panel.window.canBecomeKey)
        #expect(panel.window.alphaValue == 1 && panel.welcome.codex.isEnabled)
        try escape(in: panel.window)
        #expect(confirmations == 1)
        panel.window.performClose(nil)
        #expect(confirmations == 2)
        panel.beginStop()
        #expect(!panel.windowShouldClose(panel.window) && confirmations == 2)
        panel.stopped()
        panel.close()
        #expect(confirmations == 2 && !panel.window.isVisible)
    }
}
