import AppKit
import LilCodeClient
import LilCodeUI

/// The companion to WelcomeView. Only shown for manual setup, API billing
/// or a local server that needs an explicit idle stop.
final class LocalSetupForm: Surface, NSTextFieldDelegate {
    var send: (AccountSetupState.Action) -> Void = { _ in }
    var pick: (LocalProvider) -> Void = { _ in }
    let providers = NSSegmentedControl(
        labels: ["Codex", "Claude Code", "Codex API", "OpenCode"], trackingMode: .selectOne, target: nil,
        action: nil)
    let source = NSTextField(wrappingLabelWithString: "")
    let executable = SetupPathRow()
    let accounts = NSPopUpButton(frame: .zero, pullsDown: false)
    let model = NSTextField()
    let load = ActionButton("", "Load Accounts")
    let addAccount = ActionButton("", "Add Account…", tip: "Add Codex API Account…")
    let allow = ActionButton.checkbox("Use this separately billed API account.")
    let back = ActionButton("", "Done")
    let connect = ActionButton("", "Connect", role: .primary)
    let stop = ActionButton("", "Stop Local Server…", role: .destructive)
    let status = NSTextField(wrappingLabelWithString: "")
    let command = label("")
    let installGuide = ActionButton("arrow.up.right.square", "Installation Guide")
    let signIn = ActionButton("safari", "Sign In", role: .primary)
    let cancelSignIn = ActionButton("", "Cancel Sign-In")
    let copyLogin = ActionButton("doc.on.doc", "Copy Command")
    var copyCommand: (String) -> Bool = { command in
        let board = NSPasteboard.general
        board.clearContents()
        return board.setString(command, forType: .string)
    }
    private var login: String?
    private let mark = NSImageView()
    private let material = NSVisualEffectView()
    private let heading = label("Accounts", 25, .labelColor, .bold)
    private let box = NSBox()
    private let section = label("", 14, .labelColor, .semibold)
    private let instruction = label("", 13, .secondaryLabelColor)
    private let spinner = NSProgressIndicator()
    private let indicator = NSImageView()
    private var listed: [LocalKeyAccount]?

    init() {
        super.init()
        material.material = .windowBackground
        material.blendingMode = .behindWindow
        material.state = .active
        providers.setAccessibilityLabel("Provider and billing")
        providers.segmentDistribution = .fillEqually
        providers.controlSize = .large
        providers.target = self
        providers.action = #selector(changeProvider)
        for (index, provider) in LocalProvider.subscriptions.enumerated() {
            guard let symbol = HarnessSymbol(provider: provider.rawValue) else { continue }
            providers.setImage(symbolImage(named: symbol.rawValue), forSegment: index)
            providers.setImageScaling(.scaleProportionallyDown, forSegment: index)
        }
        providers.setImage(NSImage(systemSymbolName: "key", accessibilityDescription: nil), forSegment: 2)
        providers.setImage(NSImage(systemSymbolName: "key", accessibilityDescription: nil), forSegment: 3)
        source.textColor = .secondaryLabelColor
        box.titlePosition = .noTitle
        box.contentViewMargins = .zero
        box.contentView = executable
        executable.button.invoke = { [weak self] in
            guard let self, let provider = selectedProvider else { return }
            pick(provider)
        }
        executable.check.invoke = { [weak self] in self?.send(.checkAgain) }
        command.font = .monospacedSystemFont(ofSize: 13, weight: .medium)
        command.isSelectable = true
        mark.symbolConfiguration = .init(pointSize: 48, weight: .medium)
        mark.setAccessibilityElement(false)
        signIn.invoke = { [weak self] in self?.send(.signIn) }
        cancelSignIn.invoke = { [weak self] in self?.send(.cancelSignIn) }
        installGuide.invoke = { [weak self] in self?.send(.installGuide) }
        copyLogin.invoke = { [weak self] in self?.copySignInCommand() }
        model.placeholderString = "openai/model-id"
        model.setAccessibilityLabel("OpenCode model, starting with openai slash")
        model.delegate = self
        accounts.setAccessibilityLabel("Codex API account")
        accounts.target = self
        accounts.action = #selector(changeAccount)
        load.invoke = { [weak self] in self?.send(.loadAccounts) }
        addAccount.invoke = { [weak self] in self?.send(.addAccount) }
        allow.target = self
        allow.action = #selector(consent)
        stop.isHidden = true
        stop.isEnabled = false
        back.invoke = { [weak self] in self?.send(.back) }
        connect.invoke = { [weak self] in self?.send(.connect) }
        connect.keyEquivalent = "\r"
        for button in [back, connect, signIn, cancelSignIn, installGuide] { button.controlSize = .large }
        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false
        indicator.setAccessibilityElement(false)
        status.font = .systemFont(ofSize: 12)
        add(
            material, heading, providers, source, box, section, instruction, command, accounts, load, addAccount,
            allow, indicator, spinner, status, back, stop, connect, mark, signIn, cancelSignIn, copyLogin,
            installGuide, model)
    }

    required init?(coder: NSCoder) { nil }

    var initialFirstResponder: NSView {
        if cancelSignIn.isEnabled { return cancelSignIn }
        if login != nil { return signIn }
        if accounts.isEnabled, accounts.indexOfSelectedItem == 0 { return accounts }
        return providers
    }

    private func copySignInCommand() {
        guard let login, copyLogin.isEnabled else { return }
        let copied = copyCommand(login)
        let result = copied ? "Command Copied" : "Couldn’t Copy"
        copyLogin.icon = copied ? "checkmark" : "exclamationmark.triangle"
        copyLogin.caption(result, accessibility: result + ". Copy " + login)
        if let window, window.isVisible {
            NSAccessibility.post(
                element: window, notification: .announcementRequested,
                userInfo: [.announcement: result, .priority: NSAccessibilityPriorityLevel.high.rawValue])
        }
    }

    private var selectedProvider: LocalProvider? {
        if providers.selectedSegment == 2 { return .codex }
        if providers.selectedSegment == 3 { return .opencode }
        let list = LocalProvider.subscriptions
        guard list.indices.contains(providers.selectedSegment) else { return nil }
        return list[providers.selectedSegment]
    }

    @objc private func changeAccount() {
        send(.account(accounts.selectedItem?.representedObject as? String))
    }

    @objc private func changeProvider() {
        if providers.selectedSegment == 2 {
            send(.apiBilling)
        } else if let selectedProvider {
            send(.provider(selectedProvider))
        }
    }

    @objc private func consent() { send(.allow(allow.state == .on)) }

    func controlTextDidChange(_ notification: Notification) {
        guard notification.object as? NSTextField === model else { return }
        send(.model(model.stringValue))
    }

    private func updateAccounts(_ state: AccountSetupState) {
        if state.accounts != listed {
            listed = state.accounts
            accounts.removeAllItems()
            accounts.addItem(withTitle: "Choose an account")
            let byName = Dictionary(grouping: state.accounts, by: \.name)
            for account in state.accounts {
                let unique = byName[account.name]?.count == 1
                let title = unique ? account.name : "\(account.name) (\(account.id))"
                let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
                item.representedObject = account.id
                accounts.menu?.addItem(item)
            }
        }
        accounts.selectItem(at: state.accountID.map { accounts.indexOfItem(withRepresentedObject: $0) } ?? 0)
        accounts.toolTip = accounts.selectedItem?.title
        accounts.isEnabled = state.progress == nil && !state.accounts.isEmpty
        load.isEnabled = state.usesAPI && state.progress == nil && state.executable != nil
        addAccount.isEnabled = load.isEnabled
        load.caption(state.accounts.isEmpty && state.error == nil ? "Load Accounts" : "Reload Accounts")
        allow.isEnabled = state.progress == nil && state.accountID != nil && state.modelReady
        allow.state = state.allowsAPI ? .on : .off
    }

    func render(_ state: AccountSetupState) {
        let editing = state.progress == nil
        let api = state.usesAPI
        let provider = state.provider.title
        let codex = state.provider == .codex
        let account = codex ? "ChatGPT" : "Claude"
        let repair = state.needsSignIn
        model.isHidden = state.provider != .opencode
        model.isEnabled = editing
        if model.stringValue != state.model { model.stringValue = state.model }
        let loginCommand = codex ? "codex login" : "claude auth login --claudeai"
        for control in [accounts, load, addAccount, allow] { control.isHidden = !api }
        instruction.isHidden = api || repair
        command.isHidden = api || repair || state.executable == nil
        for view in [box, section, providers] { view.isHidden = repair }
        heading.stringValue = repair ? "Connect \(provider)" : "Accounts"
        back.caption(repair ? "Back" : "Done")
        heading.alignment = repair ? .center : .left
        source.alignment = repair ? .center : .left
        status.alignment = repair ? .center : .left
        status.font = .systemFont(ofSize: repair ? 15 : 12)
        mark.isHidden = !repair
        signIn.isHidden = !repair
        signIn.isEnabled = repair && editing
        signIn.caption("Sign In with \(account)", accessibility: "Sign in with \(account) in your browser")
        cancelSignIn.isHidden = !state.signingIn
        cancelSignIn.isEnabled = state.canCancelSignIn
        copyLogin.isHidden = !repair || state.signingIn
        copyLogin.isEnabled = repair && editing
        if repair, login != loginCommand {
            mark.image = symbolImage(named: (codex ? HarnessSymbol.codex : .claudeCode).rawValue)
            mark.contentTintColor = codex ? .labelColor : .systemOrange
            copyLogin.icon = "doc.on.doc"
            copyLogin.caption("Copy Command", accessibility: "Copy " + loginCommand)
            copyLogin.toolTip = loginCommand
        }
        login = repair ? loginCommand : nil
        updateAccounts(state)
        providers.selectedSegment =
            api ? (codex ? 2 : 3) : LocalProvider.subscriptions.firstIndex(of: state.provider) ?? -1
        providers.isEnabled = editing
        executable.update(state)
        back.isEnabled = editing
        installGuide.isHidden = state.executable != nil || state.canStop
        installGuide.isEnabled = !installGuide.isHidden && editing
        installGuide.setAccessibilityLabel("Open the official \(provider) installation guide in your browser")
        connect.isHidden = !installGuide.isHidden
        connect.isEnabled = state.canConnect
        stop.isHidden = !state.canStop
        stop.isEnabled = editing && state.canStop
        let retry = repair || (state.error != nil && (!api || state.accountID != nil))
        connect.caption(retry ? "Retry" : "Connect")
        let hint: String
        if repair {
            source.stringValue = "Sign in to use your subscription on this Mac."
            hint = ""
        } else if api {
            section.stringValue = "\(provider) API account"
            accounts.setAccessibilityLabel(section.stringValue)
            addAccount.toolTip = "Add \(provider) API Account…"
            addAccount.setAccessibilityLabel(addAccount.toolTip)
            source.stringValue =
                codex
                ? "OpenAI bills API usage separately from your ChatGPT subscription."
                : "OpenCode v2 uses a separately billed OpenAI API key."
            if state.accounts.isEmpty {
                hint = "Load or add an account on this Mac’s local server. Either action can start the server."
            } else if !state.modelReady {
                hint = "Enter the model to use for new chats, starting with openai/."
            } else if state.accountID == nil {
                hint = "Choose the account to bill when you send a message."
            } else {
                hint = "OpenAI charges this account when you send a message."
            }
        } else {
            let company = codex ? "OpenAI" : "Anthropic"
            source.stringValue = "Messages go to \(company) and count toward your \(account) subscription."
            if state.executable == nil {
                section.stringValue = "Get \(provider) for Mac"
                instruction.stringValue = "Use the installation guide to get the native Apple silicon tool."
            } else {
                section.stringValue = "Need to sign in with \(account)?"
                instruction.stringValue = "Run this command in Terminal, then choose Connect."
            }
            command.stringValue = loginCommand
            hint = ""
        }
        let missing = "After installing \(provider), choose Check Again or select the native executable."
        let manual = repair && state.error == LocalSetupError.signInRequired(state.provider).localizedDescription
        let message =
            manual
            ? "Or run \(loginCommand) in Terminal, then choose Retry."
            : state.progress ?? state.error ?? state.notice ?? (state.executable == nil ? missing : hint)
        setStatus(message, busy: !editing, failed: !manual && state.error != nil)
        needsLayout = true
    }

    private func setStatus(_ message: String, busy: Bool, failed: Bool) {
        let announce = !message.isEmpty && status.stringValue != message
        status.stringValue = message
        status.toolTip = message
        status.textColor = failed ? .labelColor : .secondaryLabelColor
        if let login, let range = message.range(of: login) {
            let text = NSMutableAttributedString(attributedString: status.attributedStringValue)
            text.addAttribute(
                .font, value: NSFont.monospacedSystemFont(ofSize: 14, weight: .semibold),
                range: NSRange(range, in: message))
            status.attributedStringValue = text
        }
        indicator.image = NSImage(
            systemSymbolName: failed ? "exclamationmark.triangle.fill" : "info.circle",
            accessibilityDescription: nil)
        indicator.contentTintColor = failed ? .systemOrange : .secondaryLabelColor
        indicator.isHidden = login != nil || busy || message.isEmpty
        if busy { spinner.startAnimation(nil) } else { spinner.stopAnimation(nil) }
        if announce, let window, window.isVisible {
            NSAccessibility.post(
                element: window, notification: .announcementRequested,
                userInfo: [.announcement: message, .priority: NSAccessibilityPriorityLevel.high.rawValue])
        }
    }

    override func layout() {
        super.layout()
        material.frame = bounds
        let left: CGFloat = 34
        let right = bounds.width - left
        let width = right - left
        align(back, x: left, midpoint: 451, width: 90)
        align(stop, x: left + 102, midpoint: 451, width: 164)
        align(connect, x: right - 112, midpoint: 451, width: 112)
        align(installGuide, x: right - 185, midpoint: 451, width: 185)
        if login != nil {
            mark.place(bounds.midX - 36, 56, 72, 72)
            heading.place(left, 142, width, 34)
            source.place(left, 184, width, 30)
            align(signIn, x: bounds.midX - 113, midpoint: 243, width: 226)
            align(cancelSignIn, x: bounds.midX - 90, midpoint: 368, width: 180)
            status.place(left + 18, 292, width - 36, 58)
            spinner.place(bounds.midX - 8, 266, 16, 16)
            align(copyLogin, x: bounds.midX - 81, midpoint: 368, width: 162)
            return
        }
        heading.place(left, 40, width, 34)
        align(providers, x: left, midpoint: 103, width: width)
        source.place(left, 132, width, 36)
        box.place(left, 177, width, 64)
        section.place(left, 260, model.isHidden ? width : width / 2, 21)
        model.place(left + width / 2, 257, width / 2, 25)
        instruction.place(left, 289, width, 20)
        command.place(left, 316, width, 22)
        align(accounts, x: left, midpoint: 301, width: width - 251)
        align(load, x: right - 243, midpoint: 301, width: 126)
        align(addAccount, x: right - 109, midpoint: 301, width: 109)
        allow.place(left, 326, width, 20)
        let area = NSRect(x: left + 22, y: 358, width: width - 22, height: 62)
        let h = min(area.height, status.cell?.cellSize(forBounds: area).height ?? area.height)
        let top = area.midY - h / 2
        indicator.place(left, top, 16, 16)
        spinner.place(left, top, 16, 16)
        status.place(area.minX, top, area.width, h)
    }
}

final class SetupPathRow: Surface {
    let button = ActionButton("", "Choose…", tip: "Choose executable")
    let check = ActionButton("arrow.clockwise", tip: "Check Again")
    private let icon = NSImageView()
    private let name = label("", 13, .labelColor, .semibold)
    private let path = label("", 12, .secondaryLabelColor)

    init() {
        super.init()
        icon.image = NSImage(systemSymbolName: "terminal", accessibilityDescription: nil)
        icon.symbolConfiguration = .init(pointSize: 17, weight: .regular)
        icon.contentTintColor = .secondaryLabelColor
        icon.setAccessibilityElement(false)
        path.lineBreakMode = .byTruncatingMiddle
        add(icon, name, path, check, button)
    }

    required init?(coder: NSCoder) { nil }

    func update(_ state: AccountSetupState) {
        let provider = state.provider.title
        let nameText = state.executable == nil ? provider : "\(provider) executable"
        name.stringValue = nameText + (state.isDetected ? " · Detected" : "")
        path.stringValue = state.executable?.path ?? "Not found"
        path.toolTip = state.executable?.path
        button.setAccessibilityLabel("Choose \(provider) executable")
        check.caption(state.executable == nil ? "Check Again" : "", accessibility: "Check again for \(provider)")
        button.isEnabled = state.progress == nil
        check.isEnabled = button.isEnabled
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let right = bounds.width - 14
        let center = bounds.midY
        let width = check.title.isEmpty ? 30.0 : 115.0
        icon.place(14, center - 12, 24, 24)
        name.place(48, center - 19, right - 152 - width, 18)
        path.place(48, center + 1, right - 152 - width, 18)
        align(check, x: right - 94 - width, midpoint: center, width: width)
        align(button, x: right - 86, midpoint: center, width: 86)
    }
}

// Button and pop-up bezels use different frame insets across AppKit versions.
@MainActor
private func align(_ control: NSControl, x: CGFloat, midpoint: CGFloat, width: CGFloat) {
    let insets = control.alignmentRectInsets
    let height = control.fittingSize.height
    control.place(
        x - insets.left, midpoint - (height + insets.top - insets.bottom) / 2,
        width + insets.left + insets.right, height)
}
