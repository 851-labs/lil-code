import AppKit
import Testing

@testable import LilCodeLive

@MainActor
struct LocalSetupPanelTests {
    private let codex = URL(filePath: "/Example/bin/codex")
    private let claude = URL(filePath: "/Example/bin/claude")
    private let project = URL(filePath: "/Example/Project")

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
        form.stop.performClick(nil)
        let earlier = try #require(reply)
        form.send(.mode(.coding))
        #expect(form.stop.isHidden)
        earlier(true)
        panel.offerStop("Other options") { Issue.record("Closed panel") }
        form.stop.performClick(nil)
        panel.close()
        reply?(true)
    }

    @Test func explicitConsentFollowsEachChoice() throws {
        _ = NSApplication.shared
        var submissions = [LocalSelection]()
        let panel = LocalSetupPanel(
            detected: [.claude: claude], onLoadAccounts: { _ in Issue.record("Unexpected account load") },
            onConnect: { submissions.append($0) })
        defer { panel.close() }
        let form = panel.form
        let custom = URL(filePath: "/Example/native/codex")
        var folder = project
        form.pick = { [weak form] choice in
            form?.send(choice.action(for: choice == .project ? folder : custom))
        }
        #expect(form.providers.selectedSegment == 1)
        #expect(form.status.stringValue.contains("claude auth login"))
        #expect(!form.trust.isEnabled && !form.connect.isEnabled)
        form.project.button.performClick(nil)
        form.trust.performClick(nil)
        form.allow.performClick(nil)
        #expect(form.connect.isEnabled)

        form.providers.selectedSegment = 0
        #expect(form.providers.sendAction(form.providers.action, to: form.providers.target))
        #expect(form.trust.state == .on && form.allow.state == .off)
        #expect(!form.allow.isEnabled)
        form.send(.executable(.claude, claude))
        #expect(!form.allow.isEnabled)
        form.send(.connect)
        #expect(submissions.isEmpty)
        form.executable.button.performClick(nil)
        form.allow.performClick(nil)
        #expect(form.connect.isEnabled)
        folder = URL(filePath: "/Example/New Project")
        form.project.button.performClick(nil)
        #expect(form.trust.state == .off && form.allow.state == .on)
        #expect(!form.connect.isEnabled)
        form.trust.performClick(nil)
        form.executable.button.performClick(nil)
        #expect(form.allow.state == .off && !form.connect.isEnabled)
        form.allow.performClick(nil)
        form.connect.performClick(nil)
        let selected = try #require(submissions.first)
        #expect(selected.project == folder && selected.provider == .codex)
        #expect(selected.launch == ServiceLaunch(codex: custom, claude: claude, providerNetwork: true))
        #expect(!panel.window.isVisible)
    }

    @Test func savedSelectionRequiresFreshConsentAndRetryIsExplicit() throws {
        _ = NSApplication.shared
        let saved = LocalSelection(provider: .codex, executable: codex, project: project)
        var submissions = [LocalSelection]()
        let panel = LocalSetupPanel(
            detected: [:], selection: saved, onLoadAccounts: { _ in Issue.record("Unexpected account load") },
            onConnect: { submissions.append($0) })
        defer { panel.close() }
        let form = panel.form
        #expect(form.trust.state == .off && form.allow.state == .off)
        form.send(.connect)
        form.trust.performClick(nil)
        form.send(.connect)
        #expect(submissions.isEmpty)
        form.allow.performClick(nil)
        form.connect.performClick(nil)
        panel.setBusy("Checking your sign-in…")
        #expect(form.status.stringValue == "Checking your sign-in…")
        #expect(!form.connect.isEnabled && !form.providers.isEnabled)
        #expect(!form.trust.isEnabled && !form.allow.isEnabled)
        #expect(!form.executable.button.isEnabled && !form.project.button.isEnabled)
        #expect(form.cancel.isEnabled)
        form.send(.connect)
        form.send(.provider(.claude))
        form.send(.project(URL(filePath: "/Example/Other")))
        let failure = try #require(LocalSetupError.signInRequired(.codex).errorDescription)
        panel.showError(failure)
        #expect(submissions == [saved])
        #expect(form.connect.isEnabled && form.connect.title == "Retry")
        #expect(form.status.stringValue == failure)
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            panel.window.appearance = NSAppearance(named: appearance)
            panel.window.layoutIfNeeded()
            form.layoutSubtreeIfNeeded()
            let full = NSRect(x: 0, y: 0, width: form.status.bounds.width, height: 1_000)
            let size = try #require(form.status.cell?.cellSize(forBounds: full))
            #expect(size.height <= form.status.bounds.height)
            #expect(!form.status.frame.intersects(form.cancel.frame))
            #expect(form.status.visibleRect.contains(form.status.bounds))
            #expect(!panel.window.isVisible)
        }
        form.connect.performClick(nil)
        #expect(submissions == [saved, saved])
    }

    @Test func codingNeedsAnExplicitLoadAndSpecificBillingAccount() throws {
        _ = NSApplication.shared
        let saved = LocalSelection(
            provider: .claude, executable: URL(filePath: "/Example/custom/claude"), project: project,
            detected: [.codex: URL(filePath: "/Example/custom/codex")])
        var launches = [ServiceLaunch]()
        var submissions = [LocalSelection]()
        let panel = LocalSetupPanel(
            detected: [.codex: codex, .claude: claude], selection: saved,
            onLoadAccounts: { launches.append($0) }, onConnect: { submissions.append($0) })
        defer { panel.close() }
        let form = panel.form
        form.trust.performClick(nil)
        form.allow.performClick(nil)
        form.modes.selectedSegment = 1
        #expect(form.modes.sendAction(form.modes.action, to: form.modes.target))
        #expect(form.providers.segmentCount == 3 && form.providers.selectedSegment == 1)
        #expect(form.accounts.isHidden && form.source.stringValue.contains("Claude.ai"))
        form.providers.selectedSegment = 2
        #expect(form.providers.sendAction(form.providers.action, to: form.providers.target))
        #expect(!form.accounts.isHidden && form.source.isHidden)
        #expect(form.trust.state == .off && form.allow.state == .off)
        #expect(launches.isEmpty && !form.allow.isEnabled)
        form.load.performClick(nil)
        form.send(.loadAccounts)
        #expect(launches == [saved.launch])
        #expect(!form.load.isEnabled && !form.modes.isEnabled)
        panel.showAccounts([.init(id: "first", name: "Team"), .init(id: "second", name: "Team")])
        #expect(form.accounts.indexOfSelectedItem == 0 && !form.allow.isEnabled)
        #expect(form.accounts.itemTitle(at: 1) != form.accounts.itemTitle(at: 2))
        form.trust.performClick(nil)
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
        #expect(selected.launch == launches.first)
        #expect(selected.project == project && submissions.count == 1)
    }

    @Test func reloadingAccountsAndChangingToolsNeverFallBackToSubscription() {
        _ = NSApplication.shared
        let saved = LocalSelection(provider: .codex, executable: codex, project: project, keyAccountID: "old")
        var launches = [ServiceLaunch]()
        let panel = LocalSetupPanel(
            detected: [:], selection: saved, onLoadAccounts: { launches.append($0) },
            onConnect: { _ in Issue.record("Unexpected fallback") })
        defer { panel.close() }
        let form = panel.form
        let old = LocalKeyAccount(id: "old", name: "Work")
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
        form.trust.performClick(nil)
        form.allow.performClick(nil)
        #expect(form.connect.isEnabled)
        form.send(.executable(.codex, URL(filePath: "/Example/custom/codex")))
        #expect(!form.accounts.isEnabled && form.allow.state == .off)
        #expect(!form.connect.isEnabled && form.providers.selectedSegment == 2)
        form.send(.connect)
        form.send(.mode(.chat))
        #expect(!form.providers.isHidden && form.allow.state == .off && form.trust.state == .off)
        form.send(.connect)
        #expect(launches.count == 3)
    }

    @Test func returnRequiresConsentAndEscapeCancelsWhileBusy() throws {
        _ = NSApplication.shared
        let saved = LocalSelection(provider: .codex, executable: codex, project: project)
        var submissions = [LocalSelection]()
        var cancellations = 0
        let panel = LocalSetupPanel(
            detected: [:], selection: saved, onLoadAccounts: { _ in Issue.record("Unexpected account load") },
            onConnect: { submissions.append($0) }, onCancel: { cancellations += 1 })
        defer { panel.close() }
        let window = panel.window
        #expect(!window.isExcludedFromWindowsMenu && window.styleMask.contains(.closable))
        func key(_ value: String, _ code: UInt16) throws {
            let event = try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: window.windowNumber, context: nil, characters: value,
                    charactersIgnoringModifiers: value, isARepeat: false, keyCode: code))
            _ = window.performKeyEquivalent(with: event)
        }
        try key("\r", 36)
        #expect(submissions.isEmpty)
        panel.form.trust.performClick(nil)
        panel.form.allow.performClick(nil)
        try key("\r", 36)
        try key("\r", 36)
        #expect(submissions == [saved])
        try key("\u{1b}", 53)
        #expect(cancellations == 1)
        #expect(!window.isVisible)
    }

    @Test func userDismissalCancelsOnceAndProgrammaticCloseDoesNot() {
        _ = NSApplication.shared
        var cancellations = 0
        for userClose in [true, false] {
            let panel = LocalSetupPanel(
                detected: [:], onLoadAccounts: { _ in Issue.record("Unexpected account load") },
                onConnect: { _ in Issue.record("Unexpected connection") },
                onCancel: { cancellations += 1 })
            panel.setBusy("Starting…")
            if userClose { panel.form.cancel.performClick(nil) }
            panel.close()
            panel.window.close()
            panel.showError("Late completion")
            #expect(panel.form.status.stringValue == "Starting…")
            #expect(cancellations == 1)
        }
    }
}
