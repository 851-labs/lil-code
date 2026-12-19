import AppKit
import LilCodeUI

final class LocalSetupForm: Surface {
    static let size = NSSize(width: 536, height: 462)
    var send: (LocalSetupState.Action) -> Void = { _ in }
    var pick: (LocalSetupPanel.Choice) -> Void = { _ in }
    let modes = NSSegmentedControl(
        labels: ["Local Chat", "Project Coding"], trackingMode: .selectOne, target: nil, action: nil)
    let accounts = NSPopUpButton(frame: .zero, pullsDown: false)
    let load = Tool("", "Load Accounts")
    let addAccount = Tool("", "Add Account…", tip: "Add Codex Account…")
    private var listed: [LocalKeyAccount]?
    let providers = NSSegmentedControl(
        labels: LocalProvider.allCases.map(\.title), trackingMode: .selectOne, target: nil, action: nil)
    let source = label("", 12, .secondaryLabelColor)
    let executable = SetupPathRow("terminal", "Executable")
    let project = SetupPathRow("folder", "Project folder")
    let trust = NSButton(checkboxWithTitle: "I trust this project folder.", target: nil, action: nil)
    let allow = NSButton(checkboxWithTitle: "", target: nil, action: nil)
    let cancel = Tool("", "Cancel")
    let connect = Tool("", "Connect")
    let stop = Tool("", "Stop Local Server…")
    let status = NSTextField(wrappingLabelWithString: "")
    private let spinner = NSProgressIndicator()
    private let indicator = NSImageView()
    private let detail = NSTextField(wrappingLabelWithString: "")
    private let network = NSTextField(wrappingLabelWithString: "")
    private let box = NSBox()
    private let divider = NSBox()
    private let paths = Surface()

    init() {
        super.init(.windowBackgroundColor)
        modes.setAccessibilityLabel("Access")
        modes.controlSize = .large
        modes.segmentDistribution = .fillEqually
        modes.target = self
        modes.action = #selector(selectAccessMode)
        for (index, symbol) in ["bubble.left", "chevron.left.forwardslash.chevron.right"].enumerated() {
            modes.setImage(NSImage(systemSymbolName: symbol, accessibilityDescription: nil), forSegment: index)
        }
        accounts.setAccessibilityLabel("Codex API account")
        accounts.target = self
        accounts.action = #selector(changeAccount)
        load.invoke = { [weak self] in self?.send(.loadAccounts) }
        addAccount.invoke = { [weak self] in self?.send(.addAccount) }
        providers.setAccessibilityLabel("Provider and billing")
        providers.setLabel("Codex · ChatGPT", forSegment: 0)
        source.alignment = .center
        providers.segmentDistribution = .fillEqually
        providers.target = self
        providers.action = #selector(changeProvider)
        for (index, provider) in LocalProvider.allCases.enumerated() {
            guard let symbol = HarnessSymbol(provider: provider.rawValue) else { continue }
            providers.setImage(symbolImage(named: symbol.rawValue), forSegment: index)
            providers.setImageScaling(.scaleProportionallyDown, forSegment: index)
        }
        detail.textColor = .secondaryLabelColor
        for field in [network, status] {
            field.font = .systemFont(ofSize: 12)
            field.textColor = .secondaryLabelColor
        }
        box.titlePosition = .noTitle
        box.contentViewMargins = .zero
        box.contentView = paths
        divider.boxType = .separator
        paths.add(executable, divider, project)
        executable.button.invoke = { [weak self] in
            guard let self, let provider = selectedProvider else { return }
            pick(.executable(provider))
        }
        project.button.invoke = { [weak self] in self?.pick(.project) }
        for button in [trust, allow] {
            button.target = self
            button.action = #selector(consent(_:))
        }
        connect.invoke = { [weak self] in self?.send(.connect) }
        connect.keyEquivalent = "\r"
        cancel.keyEquivalent = "\u{1b}"
        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false
        indicator.setAccessibilityElement(false)
        add(
            modes, detail, providers, source, accounts, load, addAccount, box, trust, allow, network, indicator,
            spinner,
            status,
            stop, cancel, connect)
    }

    required init?(coder: NSCoder) { nil }

    private var selectedProvider: LocalProvider? {
        if providers.selectedSegment == 2 { return .codex }
        let providersList = LocalProvider.allCases
        guard providersList.indices.contains(providers.selectedSegment) else { return nil }
        return providersList[providers.selectedSegment]
    }

    @objc private func selectAccessMode() {
        if let mode = LocalSetupState.Mode(rawValue: modes.selectedSegment) { send(.mode(mode)) }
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

    @objc private func consent(_ button: NSButton) {
        send(button === trust ? .trust(button.state == .on) : .allow(button.state == .on))
    }

    private func updateAccounts(_ state: LocalSetupState) {
        if state.accounts != listed {
            listed = state.accounts
            accounts.removeAllItems()
            accounts.addItem(withTitle: "Choose an account")
            let symbol = symbolImage(named: HarnessSymbol.codex.rawValue)
            accounts.item(at: 0)?.image = symbol
            let byName = Dictionary(grouping: state.accounts, by: \.name)
            for account in state.accounts {
                let unique = byName[account.name]?.count == 1
                let title = unique ? account.name : "\(account.name) (\(account.id))"
                let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
                item.image = symbol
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
    }

    func render(_ state: LocalSetupState) {
        let editing = state.progress == nil
        let chat = state.mode == .chat
        modes.selectedSegment = state.mode.rawValue
        modes.isEnabled = editing
        let api = state.usesAPI
        let count = chat ? 2 : 3
        if providers.segmentCount != count {
            providers.segmentCount = count
            if !chat {
                providers.setLabel("Codex API key", forSegment: 2)
                providers.setImage(NSImage(systemSymbolName: "key", accessibilityDescription: nil), forSegment: 2)
            }
        }
        accounts.isHidden = !api
        load.isHidden = !api
        addAccount.isHidden = !api
        source.isHidden = api
        updateAccounts(state)
        providers.selectedSegment = api ? 2 : LocalProvider.allCases.firstIndex(of: state.provider) ?? -1
        providers.isEnabled = editing
        let provider = state.provider.title
        executable.update(
            url: state.executable, placeholder: "Choose the native \(provider) executable.",
            title: "\(provider) executable" + (state.isDetected ? " · Detected" : ""))
        project.update(url: state.project, placeholder: "Choose a folder on this Mac.", title: "Project folder")
        executable.button.isEnabled = editing
        project.button.isEnabled = editing
        trust.title = chat ? "I trust this project folder." : "I trust this folder for project coding."
        trust.isEnabled = editing && state.project != nil
        trust.state = state.trustsProject ? .on : .off
        allow.isEnabled = editing && state.canAllow
        allow.state = state.allowsProvider ? .on : .off
        connect.isEnabled = state.canConnect
        stop.isHidden = !state.canStop
        stop.isEnabled = editing && state.canStop
        connect.caption(state.error != nil && (!api || state.accountID != nil) ? "Retry" : "Connect")
        let hint: String
        if !api {
            let login = state.provider == .codex ? "codex login" : "claude auth login"
            let account = state.provider == .codex ? "ChatGPT" : "Claude.ai"
            source.stringValue = "Uses the \(account) sign-in for \(provider) on this Mac."
            detail.stringValue =
                chat
                ? "Local Chat runs in isolation. It can’t read project files, change files or run commands."
                : "\(provider) can read files and request edits or commands in this folder or a new worktree."
            allow.title =
                chat
                ? "Use my \(account) subscription for Local Chat."
                : "Use my \(account) subscription for coding in this project."
            let data = chat ? "Messages" : "Messages and project data"
            network.stringValue =
                chat
                ? "\(data) go to your provider and count toward your plan. No API key will be used."
                : "\(data) count toward your plan. Approved edits are saved. Commands run in a temporary offline copy and can’t write back to the checkout."
            hint = "To sign in, run \(login) in Terminal."
        } else {
            detail.stringValue =
                "Codex can read files and request edits or commands in this folder or a new worktree."
            allow.title = "Use this separately billed Codex API account on this Mac."
            network.stringValue =
                "Codex can send messages and project data to OpenAI. API usage is billed separately from your subscription."
            if state.executable == nil {
                hint = "Choose a native Codex executable to load accounts."
            } else if state.accounts.isEmpty {
                hint = "Load or add an account on the local server. Either action can start it."
            } else if state.accountID == nil {
                hint = "Choose the account to bill for this project."
            } else {
                hint = "Project requests use this API account."
            }
        }
        setStatus(
            state.progress ?? state.error ?? state.notice ?? hint, busy: !editing, failed: state.error != nil)
        needsLayout = true
    }

    private func setStatus(_ message: String, busy: Bool, failed: Bool) {
        let announce = failed && status.stringValue != message
        status.stringValue = message
        status.toolTip = message
        status.textColor = failed ? .labelColor : .secondaryLabelColor
        indicator.image = NSImage(
            systemSymbolName: failed ? "exclamationmark.triangle.fill" : "info.circle",
            accessibilityDescription: nil)
        indicator.contentTintColor = failed ? .systemOrange : .secondaryLabelColor
        indicator.isHidden = busy
        if busy { spinner.startAnimation(nil) } else { spinner.stopAnimation(nil) }
        if announce, let window, window.isVisible {
            NSAccessibility.post(
                element: window, notification: .announcementRequested,
                userInfo: [.announcement: message, .priority: NSAccessibilityPriorityLevel.high.rawValue])
        }
    }

    override func layout() {
        super.layout()
        let w = bounds.width - 48
        align(modes, x: 24, midpoint: 26, width: w)
        detail.place(24, 56, w, 36)
        align(providers, x: 24, midpoint: 113, width: w)
        source.place(24, 141, w, 20)
        align(accounts, x: 24, midpoint: 151, width: w - 260)
        align(load, x: w - 228, midpoint: 151, width: 132)
        align(addAccount, x: w - 88, midpoint: 151, width: 112)
        box.place(24, 178, w, 106)
        executable.place(0, 0, paths.bounds.width, 52)
        divider.place(12, 52, paths.bounds.width - 24, 1)
        project.place(0, 53, paths.bounds.width, 52)
        trust.place(24, 299, w, 20)
        allow.place(24, 326, w, 20)
        network.place(44, 350, w - 20, 33)
        let area =
            stop.isHidden
            ? NSRect(x: 45, y: 393, width: w - 215, height: 48)
            : NSRect(x: 45, y: 385, width: w - 21, height: 32)
        let h = min(area.height, status.cell?.cellSize(forBounds: area).height ?? area.height)
        let top = area.midY - h / 2
        indicator.place(24, top, 16, 16)
        spinner.place(24, top, 16, 16)
        status.place(area.minX, top, area.width, h)
        let middle = stop.isHidden ? area.midY : 434
        align(stop, x: 24, midpoint: middle, width: 165)
        align(cancel, x: w - 162, midpoint: middle, width: 86)
        align(connect, x: w - 68, midpoint: middle, width: 92)
    }
}

final class SetupPathRow: Surface {
    let button: Tool
    private let icon = NSImageView()
    private let name = label("", 12, .labelColor, .medium)
    private let path = label("", 12, .secondaryLabelColor)

    init(_ symbol: String, _ kind: String) {
        button = Tool("", "Choose…", tip: "Choose " + kind.lowercased())
        super.init()
        icon.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        icon.symbolConfiguration = .init(pointSize: 16, weight: .regular)
        icon.contentTintColor = .secondaryLabelColor
        icon.setAccessibilityElement(false)
        path.lineBreakMode = .byTruncatingMiddle
        add(icon, name, path, button)
    }

    required init?(coder: NSCoder) { nil }

    func update(url: URL?, placeholder: String, title: String) {
        name.stringValue = title
        path.stringValue = url?.path ?? placeholder
        path.toolTip = url?.path
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        icon.place(12, 15, 23, 22)
        name.place(44, 9, w - 152, 17)
        path.place(44, 27, w - 152, 17)
        align(button, x: w - 98, midpoint: 26, width: 86)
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
