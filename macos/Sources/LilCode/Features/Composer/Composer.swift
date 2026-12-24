import AppKit
import LilCodeUI

package final class Composer: Surface, NSTextViewDelegate {
    package let editor = NSTextView()
    private lazy var scroll = scrollView(editor)
    let material: NSView
    let controls = Surface()
    private let placeholder = NSTextField(labelWithString: "")
    let access = ComboBox(
        "Access", placeholder: "Search access levels…", placement: .init(side: .above), keepsMenuInWindow: true)
    let noProject = label(Access.none.rawValue, 12, .secondaryLabelColor, .medium)
    private let lock = NSImageView()
    // Leave room for "New Chat with Claude Code" next to the billing
    // description. The popover still fits inside the available window.
    let identity = ComboBox(
        "Choose Harness", placeholder: "Search harnesses…", placement: .init(side: .above, alignment: .trailing),
        maximumMenuWidth: 440, keepsMenuInWindow: true)
    let connecting = label("", 12, .secondaryLabelColor, .medium)
    private let progress = NSProgressIndicator()
    let engine = ComboBox(
        "Model", placeholder: "Search models…", placement: .init(side: .above, alignment: .trailing),
        keepsMenuInWindow: true)
    private let unavailable = ActionButton("exclamationmark.circle")
    private let submit = ActionButton.circular("arrow.up", tip: "Send")
    private let sendIcon = NSImage(systemSymbolName: "arrow.up", accessibilityDescription: "Send")
    private let stopIcon = NSImage(systemSymbolName: "stop.fill", accessibilityDescription: "Stop")
    private let model: ConversationModel
    private var previousKey: DraftKey?
    private var previousFreshIdentity: UUID?

    // Options only depend on the available accounts and their billing, the
    // current selection and whether a new chat is needed. Live replies and
    // transcript selection do not invalidate the menus.
    private struct HarnessMenu: Equatable {
        let accounts: [ConnectedState.Account]
        let harnesses: [ConnectedState.Harness]
        let pinned: Bool
    }
    private var harnessMenu: HarnessMenu?
    private var harnessChoices: [ComboOption] = []
    private struct HarnessLabel: Equatable {
        let name: String
        let provider: String
        let id: String
        let subscription: Bool
        let model: String
        let connecting: String?
    }
    private var harnessLabel: HarnessLabel?
    private var accessChoices: [Access] = []
    private var previewIdentity: Identity?
    private var previewAccounts: [Account] = []

    // A resize changes the space available to each picker, not its
    // unconstrained width. Avoid building an AppKit fitting engine on each
    // pass through layout while keeping changes to the actual label live.
    struct PickerWidth {
        private var title = ""
        private var icon: CGSize?
        private var font: NSFont?
        private var size: NSControl.ControlSize = .regular
        private var points: CGFloat?

        @MainActor mutating func measure(_ button: ComboBox) -> CGFloat {
            if let points, title == button.title, icon == button.image?.size, font == button.font,
                size == button.controlSize
            {
                return points
            }
            title = button.title
            icon = button.image?.size
            font = button.font
            size = button.controlSize
            let width = button.fitted
            points = width
            return width
        }
    }
    private var harnessWidth = PickerWidth()
    private var modelWidth = PickerWidth()
    private var accessWidth = PickerWidth()

    private static func harnessSymbol(_ provider: String) -> String {
        HarnessSymbol(provider: provider)?.rawValue ?? "person.crop.circle"
    }
    private var selections: [DraftKey: NSRange] = [:]
    private var undoHistory: [DraftKey: UndoManager] = [:]
    package var openAccounts: () -> Void = {}
    package var heightChanged: () -> Void = {}
    var draftPresenceChanged: () -> Void = {}
    package private(set) var height: CGFloat = 104

    struct DraftKey: Hashable {
        let project: String
        let thread: UUID?
        let scope: UpdateScope?
        let connected: ConnectedState.EditorScope?

        @MainActor init(_ model: ConversationModel) {
            project = model.project
            thread = model.selected
            scope = model.updates?.scope
            connected = model.connection?.state.editorScope
        }
    }

    package init(model: ConversationModel) {
        self.model = model
        if #available(macOS 26, *) {
            let glass = NSGlassEffectView()
            glass.cornerRadius = 24
            glass.contentView = controls
            material = glass
        } else {
            let effect = NSVisualEffectView()
            effect.material = .popover
            effect.blendingMode = .withinWindow
            effect.wantsLayer = true
            effect.layer?.cornerCurve = .continuous
            effect.layer?.cornerRadius = 24
            effect.layer?.masksToBounds = true
            effect.addSubview(controls)
            material = effect
        }
        super.init()
        addSubview(material)
        placeholder.font = .preferredFont(forTextStyle: .body)
        placeholder.textColor = .placeholderTextColor
        placeholder.setAccessibilityElement(false)
        editor.isRichText = false
        editor.isAutomaticQuoteSubstitutionEnabled = false
        editor.isAutomaticDashSubstitutionEnabled = false
        editor.isAutomaticTextReplacementEnabled = false
        editor.isAutomaticSpellingCorrectionEnabled = false
        editor.isContinuousSpellCheckingEnabled = false
        editor.drawsBackground = false
        editor.allowsUndo = true
        editor.isHorizontallyResizable = false
        editor.isVerticallyResizable = true
        editor.textContainerInset = .zero
        editor.textContainer?.lineFragmentPadding = 0
        editor.textContainer?.widthTracksTextView = true
        editor.autoresizingMask = [.width]
        editor.font = placeholder.font
        editor.textColor = .textColor
        editor.delegate = self
        editor.setAccessibilityLabel("Message")
        access.onSelect = { [weak model] value in
            if let item = Access(rawValue: value) { model?.perform(.access(item)) }
        }
        identity.onSelect = { [weak self] in self?.chooseAccount($0) }
        identity.lineBreakMode = .byTruncatingMiddle
        connecting.toolTip = "You can type now. Send when the account is ready."
        connecting.setAccessibilityHelp(connecting.toolTip)
        progress.style = .spinning
        progress.controlSize = .small
        progress.isDisplayedWhenStopped = false
        progress.setAccessibilityElement(false)
        engine.onSelect = { [weak model] in model?.perform(.model($0)) }
        unavailable.target = self
        unavailable.action = #selector(connect)
        submit.target = self
        submit.action = #selector(submitMessage)
        lock.setAccessibilityElement(false)
        lock.contentTintColor = .secondaryLabelColor
        lock.image = symbolImage(named: "lock")
        noProject.toolTip = "Choose a project below the New Thread composer to set file access."
        noProject.setAccessibilityHelp(noProject.toolTip)
        controls.add(
            placeholder, scroll, access, lock, noProject, identity, connecting, progress, engine, unavailable,
            submit)
    }
    required init?(coder: NSCoder) { nil }

    private static let manageID = "action:manage"

    private func chooseAccount(_ id: String) {
        if let state = model.connection?.state {
            guard !state.locked else { return }
            if id == Self.manageID {
                model.perform(.addAccount)
            } else if let harness = state.harnesses.first(where: { "harness:" + $0.id == id }) {
                model.connection?.send(.chooseHarness(harness.id))
            } else if id != state.accountID {
                model.perform(.account(id))
            } else if state.recovery != nil
                || state.accounts.contains(where: { $0.id == id && $0.needsConnection })
            {
                model.connection?.send(.chooseAccount(id))
            }
        } else if model.selected == nil {
            if id == Self.manageID { openAccounts() } else { model.perform(.account(id)) }
        }
    }

    @objc private func connect() {
        if let connection = model.connection {
            guard let action = connection.state.recovery else { return }
            if action == .retry { model.perform(.retryPending) } else { connection.send(.recover(action)) }
        } else {
            openAccounts()
        }
    }
    @objc private func submitMessage() {
        if model.current?.phase == .streaming { model.perform(.stop) } else { send() }
    }

    private func refreshChoices(_ value: Draft) {
        let live = model.connection?.state
        let hasProject = model.hasProject
        access.isHidden = !hasProject
        lock.isHidden = hasProject
        noProject.isHidden = hasProject
        engine.isHidden = live != nil
        engine.isEnabled = live == nil && !model.browsing
        let pending = live?.connecting == true
        identity.isHidden = pending
        connecting.isHidden = !pending
        if pending && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
            progress.startAnimation(nil)
        } else {
            progress.stopAnimation(nil)
        }
        if let live {
            refreshAccounts(live, modelName: value.identity.model)
        } else {
            let canSelect = model.selected == nil
            let changed = previewIdentity != value.identity || previewAccounts != model.accounts
            if changed {
                refreshPreviewChoices(value)
                previewIdentity = value.identity
                previewAccounts = model.accounts
            }
            if changed || identity.isEnabled != canSelect {
                identity.isEnabled = canSelect
                identity.toolTip = canSelect ? "Choose account" : "This thread uses \(identity.title)"
            }
        }

        let project = live?.projectPath ?? model.project
        let levels = model.accessOptions
        if accessChoices != levels || access.selectedID != value.access.rawValue {
            accessChoices = levels
            access.update(
                levels.map { ComboOption($0.rawValue, $0.rawValue, symbol: $0.symbol) },
                selected: value.access.rawValue)
        }
        if access.isEnabled != model.canChooseAccess { access.isEnabled = model.canChooseAccess }
        let help = value.access.help(for: project)
        if access.toolTip != help {
            access.toolTip = help
            access.setAccessibilityHelp(help)
        }
    }

    private func refreshAccounts(_ live: ConnectedState, modelName: String) {
        func title(_ name: String, subscription: Bool) -> String {
            subscription ? "\(name) · Subscription" : "\(name) · API billing"
        }
        let menu = HarnessMenu(accounts: live.accounts, harnesses: live.harnesses, pinned: live.selected != nil)
        let label = HarnessLabel(
            name: live.accountName, provider: live.provider, id: live.accountID,
            subscription: live.subscription, model: modelName, connecting: live.connectingTo)
        let enabled = !live.locked && !live.browsing && !live.connecting
        if identity.isEnabled != enabled { identity.isEnabled = enabled }
        guard menu != harnessMenu || label != harnessLabel else { return }
        let sameProvider = harnessLabel?.provider == label.provider && harnessLabel?.id == label.id
        harnessLabel = label
        if let provider = live.connectingTo {
            identity.isEnabled = false
            identity.dismiss()
            connecting.stringValue = "Connecting to \(provider)…"
            return
        }
        let pinned = live.selected != nil
        if menu != harnessMenu || identity.selectedID != (live.hasAccount ? live.accountID : nil) {
            let saved = live.accounts.map { account in
                let current = account.id == live.accountID
                let billing = account.subscription ? "Subscription" : "API billing"
                let label = account.subscription ? account.provider : account.name
                let name = pinned && !current ? "New Chat with " + label : label
                let info = account.needsConnection ? "Reconnect · " + billing : billing
                return ComboOption(
                    account.id, name, symbol: Self.harnessSymbol(account.provider), detail: info,
                    section: "Accounts", keywords: account.provider + " " + account.name)
            }
            let tools = live.harnesses.compactMap { item -> ComboOption? in
                guard
                    !live.accounts.contains(where: {
                        $0.provider == item.name && ($0.subscription || item.setup == .key)
                    })
                else { return nil }
                let detail: String
                switch item.setup {
                case .subscription: detail = "Connect subscription"
                case .key: detail = "Set up API billing"
                case .install: detail = "Install…"
                }
                let name = pinned && item.setup == .subscription ? "New Chat with " + item.name : item.name
                return ComboOption(
                    "harness:" + item.id, name, symbol: Self.harnessSymbol(item.name),
                    detail: detail, section: "Harnesses", keywords: "sign in " + item.id)
            }
            let manage = ComboOption(
                Self.manageID, "Manage Accounts…", symbol: "person.crop.circle",
                keywords: "settings connect sign in add key")
            harnessMenu = menu
            harnessChoices = saved + tools + [manage]
        }
        let choices = harnessChoices
        // A refresh must never change which billing source Return will select.
        let selectedID = live.hasAccount ? live.accountID : nil
        let changed = identity.options != choices
        if changed { identity.dismiss() }
        if changed || identity.selectedID != selectedID { identity.update(choices, selected: selectedID) }
        let help =
            pinned
            ? "This conversation keeps its harness. Choose another to start a new chat."
            : "Choose a harness or manage accounts."
        if live.hasAccount {
            let name = live.subscription ? live.provider : live.accountName
            let current = title(name, subscription: live.subscription)
            if identity.title != current { identity.title = current }
            if !sameProvider || changed {
                identity.image = symbolImage(named: Self.harnessSymbol(live.provider))
            }
            let provider = live.accountName == live.provider ? "" : live.provider + " · "
            let model = modelName == "Default" ? "" : " · " + modelName
            let description = provider + title(live.accountName, subscription: live.subscription) + model
            identity.toolTip = description + "\n" + help
            identity.setAccessibilityValue(description)
        } else {
            identity.image = symbolImage(named: "chevron.up.chevron.down")
            identity.toolTip = help
            identity.setAccessibilityValue("No harness selected")
        }
        identity.setAccessibilityHelp(help)
    }

    private func refreshPreviewChoices(_ value: Draft) {
        let host = value.identity.host
        let accounts = model.accounts.map { account in
            let info = account.provider + (account.connected.contains(host) ? "" : " · Disconnected")
            return ComboOption(
                account.id, account.name,
                symbol: HarnessSymbol(provider: account.provider)?.rawValue ?? "person.crop.circle", detail: info,
                section: "Accounts", keywords: host.rawValue)
        }
        let manage = ComboOption(
            Self.manageID, "Manage Accounts…", symbol: "person.crop.circle", keywords: "settings connections")
        identity.update(accounts + [manage], selected: value.identity.accountID)
        identity.image = nil
        let provider = value.identity.provider
        let icon = HarnessSymbol(provider: provider)?.rawValue ?? "cpu"
        let options = (model.account?.models ?? []).map { ComboOption($0, $0, symbol: icon, section: provider) }
        engine.update(options, selected: value.identity.model)
        engine.toolTip = "Choose a \(provider) model"
    }

    package func refresh() {
        let key = DraftKey(model)
        let value = model.draft
        let draftIdentity = model.connection?.state.freshIdentity
        // An intentional in-place change can retain the native text editor.
        // Equal text alone is never evidence that two drafts are the same.
        if let draftIdentity, draftIdentity == previousFreshIdentity, let pending = previousKey,
            pending.thread == nil, key.thread == nil, pending != key,
            pending.connected?.accountID != key.connected?.accountID
                || pending.connected?.projectID != key.connected?.projectID,
            editor.string.utf8.elementsEqual(value.text.utf8)
        {
            undoHistory[key] = undoHistory.removeValue(forKey: pending)
            previousKey = key
        }
        previousFreshIdentity = draftIdentity
        if previousKey != key {
            for box in [access, identity, engine] { box.dismiss() }
        }
        let sameText = editor.string.utf8.elementsEqual(value.text.utf8)
        let composing = editor.hasMarkedText()
        if previousKey != key || (!composing && !sameText) {
            if let previousKey { selections[previousKey] = editor.selectedRange() }
            editor.breakUndoCoalescing()
            if previousKey == key { undoHistory.removeValue(forKey: key) }
            previousKey = key
            // Crossing an account or project boundary still switches undo
            // histories. Avoid asking TextKit to replace an empty draft with
            // another empty draft unless we need to end marked input.
            if composing || !sameText || !value.text.isEmpty {
                editor.string = value.text
                let count = (value.text as NSString).length
                let range = selections[key] ?? NSRange(location: count, length: 0)
                editor.setSelectedRange(NSMaxRange(range) <= count ? range : NSRange(location: count, length: 0))
                editor.scrollRangeToVisible(editor.selectedRange())
                updateHeight()
            }
        }
        let prompt = model.selected == nil ? "Ask anything…" : "Ask a follow-up…"
        if placeholder.stringValue != prompt {
            placeholder.stringValue = prompt
            editor.setAccessibilityPlaceholderValue(prompt)
        }
        refreshChoices(value)
        // Assigning isEditable can synchronously update the system input
        // context, even when switching between two editable conversations.
        let live = model.connection?.state
        let editable = live.map { !$0.browsing && $0.acceptsDraftEdits } ?? !model.browsing
        if editor.isEditable != editable { editor.isEditable = editable }
        if let live {
            unavailable.isHidden = live.notice == nil
            unavailable.isEnabled = live.recovery != nil && !live.locked
            let title = live.notice ?? ""
            if unavailable.title != title { unavailable.caption(title) }
            unavailable.lineBreakMode = .byTruncatingMiddle
        } else {
            if model.browsing {
                unavailable.isHidden = false
                unavailable.isEnabled = false
                unavailable.caption("Archived conversation")
            } else if model.available {
                unavailable.isHidden = model.permits(value)
                unavailable.isEnabled = false
                unavailable.caption("Choose project access to start a worktree")
            } else {
                unavailable.isHidden = false
                unavailable.isEnabled = true
                unavailable.caption("Connect \(identity.title) on \(value.identity.host.rawValue) in Accounts")
            }
        }
        updateHeight()
        updateSubmit()
        needsLayout = true
    }

    private func updateSubmit() {
        placeholder.isHidden = !editor.string.isEmpty
        let phase = model.current?.phase ?? .idle
        let running = phase == .streaming
        let enabled = running ? model.canStop : model.canSend(editor.string)
        if submit.isEnabled != enabled { submit.isEnabled = enabled }
        let symbol = running ? stopIcon : sendIcon
        if submit.image !== symbol { submit.image = symbol }
        let help =
            running
            ? Shortcut.stop.help("Stop")
            : (phase.canSend ? "Send  " + Shortcut.send.description : "Respond to the pending request first")
        if submit.toolTip != help {
            submit.toolTip = help
            submit.setAccessibilityLabel(running ? "Stop" : "Send")
        }
    }

    func send() {
        guard !editor.hasMarkedText() else { return }
        let key = previousKey
        let hasInput = Draft.hasMessage(model.draft.text)
        model.perform(.send)
        if hasInput, model.draft.text.isEmpty, let key {
            undoHistory.removeValue(forKey: key)
            selections.removeValue(forKey: key)
        }
        window?.makeFirstResponder(editor)
    }

    package func undoManager(for view: NSTextView) -> UndoManager? {
        guard let previousKey else { return nil }
        if let manager = undoHistory[previousKey] { return manager }
        let manager = UndoManager()
        manager.levelsOfUndo = 80
        undoHistory[previousKey] = manager
        return manager
    }

    package func textDidChange(_ notification: Notification) {
        let text = editor.string
        let changed = model.selected != nil && model.draft.text.isEmpty != text.isEmpty
        model.draft.text = text
        if changed { draftPresenceChanged() }
        updateSubmit()
        updateHeight()
    }

    package func textView(_ textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        guard !textView.hasMarkedText(), commandSelector == #selector(NSResponder.insertNewline(_:)) else {
            return false
        }
        if NSApp.currentEvent?.modifierFlags.contains(Shortcut.newline.definition.keys[0].modifiers) == true {
            textView.insertNewlineIgnoringFieldEditor(nil)
        } else {
            send()
        }
        return true
    }

    private var noticeHeight: CGFloat {
        if unavailable.isHidden { return 0 }
        return model.connection == nil ? 28 : 20
    }

    private func updateHeight() {
        guard scroll.bounds.width > 1, let manager = editor.layoutManager, let container = editor.textContainer
        else { return }
        manager.ensureLayout(for: container)
        let used = max(manager.usedRect(for: container).height, manager.extraLineFragmentRect.maxY)
        // A one-line message and a connection notice fit in the resting
        // composer. Keep the insertion point still while the server connects.
        let minimum: CGFloat = model.connection == nil ? 104 + noticeHeight : 104
        let next = max(minimum, min(212, ceil(used) + 66) + noticeHeight)
        if height != next {
            height = next
            heightChanged()
        }
    }

    package override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        material.frame = bounds
        controls.frame = material.bounds
        placeholder.place(14, 14, w - 28, 20)
        scroll.place(16, 14, w - 32, h - 64 - noticeHeight)
        editor.minSize = NSSize(width: 0, height: scroll.contentSize.height)
        editor.setFrameSize(
            NSSize(width: scroll.contentSize.width, height: max(editor.frame.height, scroll.contentSize.height)))
        if !unavailable.isHidden {
            let size = unavailable.fittingSize
            unavailable.place(12, h - 70, min(w - 24, size.width), size.height)
        }
        let value = model.draft
        let compact = w < 490
        let center = h - 26
        submit.place(w - 42, center - 15, 30, 30)
        let gap: CGFloat = compact ? 3 : 8
        let leading: CGFloat
        if access.isHidden {
            lock.place(16, center - 8, 16, 16)
            noProject.place(36, center - 8, ceil(noProject.fittingSize.width), 17)
            leading = noProject.frame.maxX + gap
        } else {
            let short = value.access == .ask && (compact || !engine.isHidden && w < 560)
            let title = short ? "Ask to edit or run" : value.access.rawValue
            if access.title != title { access.title = title }
            access.place(12, center - 13, accessWidth.measure(access), 26)
            leading = access.frame.maxX + gap
        }
        var trailing = submit.frame.minX - gap
        if !engine.isHidden {
            let title = compact ? value.identity.model : "\(value.identity.provider) · \(value.identity.model)"
            if engine.title != title { engine.title = title }
            let reserved = min(harnessWidth.measure(identity), w * 0.25)
            let width = min(modelWidth.measure(engine), max(0, trailing - leading - reserved - gap))
            engine.place(trailing - width, center - 13, width, 26)
            trailing = engine.frame.minX - gap
        }
        if connecting.isHidden {
            let width = min(harnessWidth.measure(identity), max(0, trailing - leading))
            identity.place(trailing - width, center - 13, width, 26)
        } else {
            let inset: CGFloat = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion ? 0 : 22
            let width = min(ceil(connecting.fittingSize.width), max(0, trailing - leading - inset - gap))
            connecting.place(trailing - width - gap, center - 8, width, 17)
            progress.place(connecting.frame.minX - 22, center - 8, 16, 16)
        }
        updateHeight()
    }
}

extension Access {
    fileprivate var symbol: String {
        switch self {
        case .none: "lock"
        case .readOnly: "eye"
        case .ask: "checkmark.shield"
        }
    }

    fileprivate func help(for project: String) -> String {
        switch self {
        case .none: "No file access or commands in \(project)."
        case .readOnly: "Read files in \(project). No edits or commands."
        case .ask: "Read files in \(project). Ask before each edit or command."
        }
    }
}
