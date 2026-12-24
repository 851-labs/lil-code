import AppKit
import Testing

@testable import LilCodeClient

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
    func onlyAnExplicitSignInStartsTheChosenLogin(_ provider: LocalProvider) async throws {
        _ = NSApplication.shared
        var signIns = [AccountChoice]()
        var checks = [AccountChoice]()
        var cancels = 0
        let tools: [LocalProvider: URL] = [.codex: codex, .claude: claude]
        var pending: CheckedContinuation<AccountSetupClient.SignIn, Never>?
        let panel = makeSetupPanel(
            detected: tools,
            signIn: { choice in
                signIns.append(choice)
                let result = await withCheckedContinuation { pending = $0 }
                if Task.isCancelled { cancels += 1 }
                return result
            },
            connect: { checks.append($0) }, onCancel: { Issue.record("Unexpected dismissal") })
        defer {
            panel.close()
            pending?.resume(returning: .cancelled())
        }
        func complete(_ result: AccountSetupClient.SignIn) async throws {
            let request = try #require(pending)
            pending = nil
            request.resume(returning: result)
            await panel.model?.operation?.value
        }
        let form = panel.form
        form.send(.signIn)
        panel.form.send(.provider(provider))
        panel.form.connect.performClick(nil)
        let selection = try #require(checks.first)
        #expect(selection.provider == provider && selection.isSubscription)
        panel.requireSignIn(provider)
        #expect(panel.window.firstResponder === form.signIn)
        #expect(form.signIn.isEnabled && form.cancelSignIn.isHidden && signIns.isEmpty)
        #expect(form.signIn.accessibilityLabel()?.contains("browser") == true)

        form.signIn.performClick(nil)
        try await eventually { pending != nil }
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
        #expect(panel.model?.operation?.isCancelled == true)
        #expect(!form.cancelSignIn.isEnabled && !form.connect.isEnabled)
        try await complete(.signedIn)
        #expect(cancels == 1)
        #expect(form.signIn.isEnabled && form.copyLogin.isEnabled && form.connect.isEnabled)
        #expect(form.status.stringValue == "Sign-in canceled.")
        form.connect.performClick(nil)
        #expect(checks == [selection, selection] && signIns == [selection])

        panel.showError("Try signing in again.", signIn: provider)
        form.signIn.performClick(nil)
        try await eventually { pending != nil }
        try escape(in: panel.window)
        #expect(panel.model?.operation?.isCancelled == true)
        try await complete(.cancelled(draftPreserved: true))
        #expect(cancels == 2 && form.status.stringValue.contains("draft is still here"))
        form.signIn.performClick(nil)
        try await eventually { pending != nil }
        try await complete(.signedIn)
        #expect(checks == [selection, selection, selection])
        form.send(.cancelSignIn)
        #expect(form.cancelSignIn.isHidden && !form.signIn.isEnabled)
        #expect(cancels == 2 && signIns == [selection, selection, selection])
        #expect(!panel.window.isVisible)
    }

    @Test func apiAccountsNeverOfferSubscriptionLogin() {
        _ = NSApplication.shared
        let paid = AccountChoice(provider: .codex, executable: codex, keyAccountID: "paid")
        let panel = makeSetupPanel(
            detected: [:], selection: paid)
        defer { panel.close() }
        panel.showError("Reload API accounts.", signIn: .codex)
        #expect(panel.form.signIn.isHidden && panel.form.copyLogin.isHidden && !panel.form.accounts.isHidden)
        panel.form.send(.signIn)
    }

    @Test(arguments: LocalProvider.subscriptions)
    func missingToolOpensOnlyAnExplicitOfficialGuide(_ provider: LocalProvider) throws {
        _ = NSApplication.shared
        var opened = [URL]()
        let panel = makeSetupPanel(
            detected: [:],
            openGuide: { url in
                opened.append(url)
                return false
            })
        defer { panel.close() }
        panel.form.send(.provider(provider))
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
        let panel = AccountSetupPanel(onGetStarted: {})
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

        try await Task.sleep(for: .milliseconds(260))
        #expect(!panel.window.isVisible && editor.input == "A")

        let reduced = AccountSetupPanel(onGetStarted: {})
        reduced.window.level = editor.window.level
        reduced.window.orderBack(nil)
        reduced.depart(over: editor.window, reduceMotion: true)
        #expect(!reduced.window.isVisible && editor.window.firstResponder === input)
    }

    @Test func accountSettingsHonorCloseVetoDuringRecovery() throws {
        _ = NSApplication.shared
        var confirmations = 0
        let panel = makeSetupPanel(
            detected: [.codex: codex],
            onCancel: { Issue.record("The draft is still open") })
        panel.shouldDismiss = {
            confirmations += 1
            return false
        }
        panel.showError("Check your connection.")
        #expect(!panel.window.ignoresMouseEvents && panel.window.canBecomeKey)
        #expect(panel.window.alphaValue == 1 && panel.form.connect.isEnabled)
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
