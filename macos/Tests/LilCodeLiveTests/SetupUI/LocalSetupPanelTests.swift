import AppKit
import LilCodeClient
import Testing

@testable import LilCodeLive

@MainActor
struct LocalSetupPanelTests {
    private let codex = URL(filePath: "/Example/bin/codex")
    private let claude = URL(filePath: "/Example/bin/claude")

    private func key(
        _ value: String, _ code: UInt16, in window: NSWindow, modifiers: NSEvent.ModifierFlags = []
    ) throws -> NSEvent {
        try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: value,
                charactersIgnoringModifiers: value, isARepeat: false, keyCode: code))
    }

    @Test(arguments: LocalProvider.subscriptions)
    func firstClickUsesTheChosenSubscriptionAndNeverLoadsAPIAccounts(_ provider: LocalProvider) throws {
        _ = NSApplication.shared
        var submissions = [LocalSelection]()
        let tools: [LocalProvider: URL] = [.codex: codex, .claude: claude]
        let panel = LocalSetupPanel(
            detected: tools, onLoadAccounts: { _ in Issue.record("Unexpected account load") },
            onConnect: { submissions.append($0) })
        defer { panel.close() }
        let welcome = panel.welcome
        let button = provider == .codex ? welcome.codex : welcome.claude
        #expect(panel.window.contentView === welcome)
        #expect(!panel.window.isRestorable && panel.window.styleMask.contains(.fullSizeContentView))
        #expect(button.accessibilityLabel()?.contains("subscription") == true)
        button.performClick(nil)
        try #require(submissions.count == 1)
        let tool = try #require(tools[provider])
        #expect(submissions[0] == LocalSelection(provider: provider, executable: tool, detected: tools))
        #expect(submissions[0].isSubscription && submissions[0].keyAccountID == nil)
        #expect(!welcome.codex.isEnabled && !welcome.claude.isEnabled && !welcome.more.isEnabled)
        panel.form.send(.subscription(provider))
        panel.form.send(.options())
        panel.form.send(.connect)
        #expect(submissions.count == 1 && panel.window.contentView === welcome)
        panel.showError("Try again")
        #expect(panel.window.firstResponder === button)
        #expect(welcome.codex.isEnabled && welcome.claude.isEnabled && welcome.more.isEnabled)
        #expect(!panel.window.isVisible)
    }

    @Test(arguments: LocalProvider.subscriptions)
    func keyboardSubmissionAndSignInRepairRetryOnlyTheRequestedSubscription(_ provider: LocalProvider) throws {
        _ = NSApplication.shared
        let tool = provider == .codex ? codex : claude
        let login = provider == .codex ? "codex login" : "claude auth login --claudeai"
        var copies = [String]()
        var submissions = [LocalSelection]()
        let panel = LocalSetupPanel(
            detected: [provider: tool], onLoadAccounts: { _ in Issue.record("Unexpected account load") },
            onConnect: { submissions.append($0) })
        defer { panel.close() }
        let window = panel.window
        let form = panel.form
        form.copyCommand = {
            copies.append($0)
            return true
        }
        let first = provider == .codex ? panel.welcome.codex : panel.welcome.claude
        #expect(window.initialFirstResponder === first && window.firstResponder === first)
        let event = try key("\r", 36, in: window)
        window.firstResponder?.keyDown(with: event)
        let saved = LocalSelection(provider: provider, executable: tool)
        #expect(submissions == [saved])
        panel.showError(LocalSetupError.signInRequired(provider).localizedDescription, signIn: provider)
        #expect(window.contentView === form && form.providers.isHidden)
        #expect(form.accounts.isHidden && form.allow.isHidden && form.copyLogin.isEnabled)
        #expect(form.status.stringValue.contains(login) && form.connect.title == "Retry")
        #expect(copies.isEmpty)
        form.copyLogin.performClick(nil)
        #expect(copies == [login] && submissions == [saved])
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            window.appearance = NSAppearance(named: appearance)
            window.layoutIfNeeded()
            form.layoutSubtreeIfNeeded()
            let full = NSRect(x: 0, y: 0, width: form.status.bounds.width, height: 1_000)
            let size = try #require(form.status.cell?.cellSize(forBounds: full))
            #expect(size.height <= form.status.bounds.height)
            #expect(!form.status.frame.intersects(form.copyLogin.frame))
            #expect(form.status.visibleRect.contains(form.status.bounds))
        }
        _ = window.performKeyEquivalent(with: event)
        _ = window.performKeyEquivalent(with: event)
        #expect(submissions == [saved, saved])
        #expect(!form.copyLogin.isEnabled && !form.connect.isEnabled && !form.back.isEnabled)
    }

    @Test func missingToolCanBeChosenWithoutGrantingProjectAccess() throws {
        _ = NSApplication.shared
        var submissions = [LocalSelection]()
        let panel = LocalSetupPanel(
            detected: [.claude: claude], onLoadAccounts: { _ in Issue.record("Unexpected account load") },
            onConnect: { submissions.append($0) })
        defer { panel.close() }
        let form = panel.form
        let custom = URL(filePath: "/Example/native/codex")
        form.pick = { [weak form] provider in form?.send(.executable(provider, custom)) }
        panel.welcome.codex.performClick(nil)
        #expect(panel.window.contentView === form)
        #expect(form.providers.selectedSegment == 0 && form.status.stringValue.contains("Check Again"))
        #expect(!form.connect.isEnabled && form.accounts.isHidden && form.allow.isHidden)
        form.send(.executable(.claude, claude))
        form.send(.connect)
        #expect(submissions.isEmpty)
        form.executable.button.performClick(nil)
        #expect(form.connect.isEnabled && submissions.isEmpty)
        form.connect.performClick(nil)
        let selected = try #require(submissions.first)
        #expect(selected.provider == .codex && selected.isSubscription)
        #expect(selected.launch == ServiceLaunch(codex: custom, claude: claude, providerNetwork: true))
        panel.showError("Choose an installed Codex tool.", missingTool: .codex)
        #expect(!form.connect.isEnabled && form.executable.check.isEnabled)
        form.back.performClick(nil)
        #expect(panel.window.contentView === panel.welcome)
        panel.welcome.codex.performClick(nil)
        #expect(panel.window.contentView === form && submissions.count == 1)
    }

    @Test func checkingAgainFindsANewInstallationButNeverStartsIt() async throws {
        _ = NSApplication.shared
        let tool = claude
        var submissions = [LocalSelection]()
        let panel = LocalSetupPanel(
            detected: [:], detectProviders: { [.claude: tool] },
            onLoadAccounts: { _ in Issue.record("Unexpected account load") },
            onConnect: { submissions.append($0) })
        defer { panel.close() }
        let form = panel.form
        panel.welcome.claude.performClick(nil)
        form.executable.check.performClick(nil)
        #expect(!form.connect.isEnabled && !form.providers.isEnabled)
        try await eventually("Detect the newly installed tool") { form.connect.isEnabled }
        #expect(form.status.stringValue.contains("Found Claude Code") && submissions.isEmpty)
        form.connect.performClick(nil)
        #expect(submissions == [LocalSelection(provider: .claude, executable: tool)])
    }

    @Test func explicitAPIBillingNeedsALoadAndSpecificAccount() throws {
        _ = NSApplication.shared
        let saved = LocalSelection(
            provider: .claude, executable: URL(filePath: "/Example/custom/claude"),
            detected: [.codex: URL(filePath: "/Example/custom/codex")])
        var launches = [ServiceLaunch]()
        var submissions = [LocalSelection]()
        let panel = LocalSetupPanel(
            detected: [.codex: codex, .claude: claude], selection: saved,
            onLoadAccounts: { launches.append($0) }, onConnect: { submissions.append($0) })
        defer { panel.close() }
        let form = panel.form
        panel.welcome.more.performClick(nil)
        #expect(form.providers.segmentCount == 4 && form.providers.selectedSegment == 1)
        #expect(form.accounts.isHidden && form.source.stringValue.contains("Claude subscription"))
        form.providers.selectedSegment = 2
        #expect(form.providers.sendAction(form.providers.action, to: form.providers.target))
        #expect(!form.accounts.isHidden && form.source.stringValue.contains("separately"))
        #expect(form.allow.state == .off && !form.connect.isEnabled)
        #expect(launches.isEmpty && !form.allow.isEnabled)
        form.load.performClick(nil)
        form.send(.loadAccounts)
        #expect(launches == [saved.launch])
        #expect(!form.load.isEnabled && !form.providers.isEnabled)
        panel.showAccounts([.init(id: "first", name: "Team"), .init(id: "second", name: "Team")])
        #expect(panel.window.firstResponder === form.accounts)
        #expect(form.accounts.indexOfSelectedItem == 0 && !form.allow.isEnabled)
        #expect(form.accounts.itemTitle(at: 1) != form.accounts.itemTitle(at: 2))
        form.send(.account("unknown"))
        form.send(.allow(true))
        form.send(.connect)
        #expect(submissions.isEmpty)
        for index in [1, 2] {
            form.accounts.selectItem(at: index)
            #expect(form.accounts.sendAction(form.accounts.action, to: form.accounts.target))
            #expect(form.allow.state == .off && !form.connect.isEnabled)
            form.allow.performClick(nil)
            #expect(form.connect.isEnabled)
        }
        form.connect.performClick(nil)
        let selected = try #require(submissions.first)
        #expect(selected.provider == .codex && selected.keyAccountID == "second")
        #expect(selected.launch == launches.first && submissions.count == 1)
        panel.showError("Account temporarily unavailable.")
        #expect(form.allow.state == .off && !form.connect.isEnabled)
    }

    @Test func openCodeRequiresAnExplicitModelAndNewConsentAfterEditingIt() throws {
        _ = NSApplication.shared
        let executable = URL(filePath: "/Example/bin/opencode")
        var launches = [ServiceLaunch]()
        var submissions = [LocalSelection]()
        let panel = LocalSetupPanel(
            detected: [.opencode: executable], selection: nil,
            onLoadAccounts: { launches.append($0) }, onConnect: { submissions.append($0) })
        defer { panel.close() }
        panel.welcome.more.performClick(nil)
        let form = panel.form
        #expect(form.providers.selectedSegment == 3 && !form.model.isHidden)
        #expect(form.source.stringValue.contains("separately billed OpenAI"))
        form.load.performClick(nil)
        #expect(launches == [ServiceLaunch(opencode: executable, providerNetwork: true)])
        panel.showAccounts([.init(id: "own", name: "OpenCode API 1")])
        form.send(.account("own"))
        for invalid in ["", "other/test", "openai/", "openai/test invalid", "openai/test\n"] {
            form.send(.model(invalid))
            form.send(.allow(true))
            #expect(!form.connect.isEnabled && !form.allow.isEnabled)
        }
        form.send(.model("openai/test-1"))
        form.allow.performClick(nil)
        #expect(form.connect.isEnabled)
        form.send(.model("openai/test-2"))
        #expect(form.allow.state == .off && !form.connect.isEnabled)
        form.allow.performClick(nil)
        form.connect.performClick(nil)
        let selected = try #require(submissions.first)
        #expect(selected.provider == .opencode && selected.model == "openai/test-2")
        #expect(!selected.isSubscription && selected.keyAccountID == "own")
    }

    @Test func reloadingAccountsAndChangingToolsNeverFallBackToSubscription() {
        _ = NSApplication.shared
        let saved = LocalSelection(provider: .codex, executable: codex, keyAccountID: "old")
        var launches = [ServiceLaunch]()
        let panel = LocalSetupPanel(
            detected: [:], selection: saved, onLoadAccounts: { launches.append($0) },
            onConnect: { _ in Issue.record("Unexpected fallback") })
        defer { panel.close() }
        let form = panel.form
        let old = LocalKeyAccount(id: "old", name: "Work")
        panel.setBusy("Checking the saved account…")
        panel.showError("The saved API account is unavailable.")
        #expect(panel.window.contentView === form)
        #expect(!form.accounts.isHidden && launches.isEmpty)
        form.load.performClick(nil)
        panel.showError("Couldn’t list accounts.")
        panel.showAccounts([old])
        #expect(!form.accounts.isEnabled && form.load.isEnabled)
        form.load.performClick(nil)
        panel.showAccounts([])
        #expect(form.status.stringValue.contains("No Codex API accounts"))
        #expect(!form.allow.isEnabled && !form.connect.isEnabled)
        form.load.performClick(nil)
        panel.showAccounts([old])
        #expect(form.accounts.indexOfSelectedItem == 0)
        form.send(.account(old.id))
        form.allow.performClick(nil)
        #expect(form.connect.isEnabled)
        form.send(.executable(.codex, URL(filePath: "/Example/custom/codex")))
        #expect(!form.accounts.isEnabled && form.allow.state == .off)
        #expect(!form.connect.isEnabled && form.providers.selectedSegment == 2)
        form.send(.connect)
        form.back.performClick(nil)
        form.send(.connect)
        #expect(launches.count == 3 && panel.window.contentView === panel.welcome)
    }

    @Test func newSelectionOrClosingSetupInvalidatesAnEarlierStopSheet() throws {
        _ = NSApplication.shared
        let panel = LocalSetupPanel(
            detected: [.codex: codex], onLoadAccounts: { _ in }, onConnect: { _ in })
        var reply: (@MainActor (Bool) -> Void)?
        panel.presentStop = { _, _, answer in reply = answer }
        let form = panel.form
        panel.showError("Retry sign-in")
        #expect(form.stop.isHidden && !form.stop.isEnabled)
        panel.offerStop("Earlier version") { Issue.record("Stale approval") }
        #expect(panel.window.contentView === form && form.stop.isEnabled)
        form.stop.performClick(nil)
        let earlier = try #require(reply)
        form.send(.provider(.claude))
        #expect(form.stop.isHidden)
        panel.offerStop("Other options") { Issue.record("Closed panel") }
        earlier(true)
        form.stop.performClick(nil)
        panel.close()
        reply?(true)
    }

    @Test func escapeGoesBackOrCancelsOnceAndCannotInterruptAnIdleStop() throws {
        _ = NSApplication.shared
        var cancellations = 0
        let panel = LocalSetupPanel(
            detected: [.codex: codex], onLoadAccounts: { _ in }, onConnect: { _ in },
            onCancel: { cancellations += 1 })
        let window = panel.window
        let escape = try key("\u{1b}", 53, in: window)
        panel.offerStop("Local server needs an update.") { panel.beginStop() }
        panel.presentStop = { _, _, reply in reply(true) }
        panel.form.stop.performClick(nil)
        _ = window.performKeyEquivalent(with: escape)
        #expect(cancellations == 0 && !panel.windowShouldClose(window))
        panel.stopped()
        #expect(panel.form.connect.isEnabled && panel.form.status.stringValue.contains("Server stopped"))
        _ = window.performKeyEquivalent(with: escape)
        #expect(cancellations == 0 && window.contentView === panel.welcome)
        panel.setBusy("Starting…")
        _ = window.performKeyEquivalent(with: escape)
        panel.close()
        window.close()
        panel.showError("Late completion")
        #expect(cancellations == 1 && !window.isVisible)
    }

    @Test func commandWCanCloseFromOptions() throws {
        _ = NSApplication.shared
        var cancellations = 0
        let panel = LocalSetupPanel(
            detected: [:], onLoadAccounts: { _ in }, onConnect: { _ in },
            onCancel: { cancellations += 1 })
        panel.welcome.more.performClick(nil)
        let close = try key("w", 13, in: panel.window, modifiers: .command)
        #expect(panel.window.performKeyEquivalent(with: close))
        panel.close()
        #expect(cancellations == 1)
    }

    @Test func programmaticCloseNeverCallsUserCancellation() {
        _ = NSApplication.shared
        let panel = LocalSetupPanel(
            detected: [:], onLoadAccounts: { _ in }, onConnect: { _ in },
            onCancel: { Issue.record("Unexpected cancellation") })
        panel.close()
        panel.window.close()
    }
}
