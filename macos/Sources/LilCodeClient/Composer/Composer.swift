import AppKit
import LilCodeUI

final class Composer: Surface, NSTextViewDelegate {
    let editor = NSTextView()
    private lazy var scroll = scrollView(editor)
    let material: NSView
    let controls = Surface()
    private let placeholder = NSTextField(labelWithString: "")
    let access = ComboBox("Access", placeholder: "Search access levels…", placement: .init(side: .above))
    let subscriptionMode = label("", 12, .labelColor, .medium)
    private let modeIcon = NSImageView()
    let identity = ComboBox(
        "Account", placeholder: "Search accounts…", placement: .init(side: .above, alignment: .trailing))
    let engine = ComboBox(
        "Model", placeholder: "Search models…", placement: .init(side: .above, alignment: .trailing))
    private let unavailable = NSButton(title: "", target: nil, action: nil)
    private let submit = NSButton(title: "", target: nil, action: nil)
    private let sendIcon = NSImage(systemSymbolName: "arrow.up", accessibilityDescription: "Send")
    private let stopIcon = NSImage(systemSymbolName: "stop.fill", accessibilityDescription: "Stop")
    private let model: ConversationModel
    private var previousKey: DraftKey?
    private var selections: [DraftKey: NSRange] = [:]
    private var undoHistory: [DraftKey: UndoManager] = [:]
    var openAccounts: () -> Void = {}
    var heightChanged: () -> Void = {}
    var draftPresenceChanged: () -> Void = {}
    private(set) var height: CGFloat = 104

    struct DraftKey: Hashable {
        var project: String
        var thread: UUID?
        var scope: UpdateScope?
    }

    init(model: ConversationModel) {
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
        identity.onSelect = { [weak self] id in
            guard let self, model.selected == nil else { return }
            if id == Self.manageID { openAccounts() } else { model.perform(.account(id)) }
        }
        engine.onSelect = { [weak model] in model?.perform(.model($0)) }
        unavailable.image = NSImage(systemSymbolName: "exclamationmark.circle", accessibilityDescription: nil)
        unavailable.imagePosition = .imageLeading
        unavailable.target = self
        unavailable.action = #selector(connect)
        submit.imagePosition = .imageOnly
        submit.controlSize = .large
        if #available(macOS 26, *) {
            submit.borderShape = .circle
        } else {
            submit.bezelStyle = .circular
        }
        submit.target = self
        submit.action = #selector(submitMessage)
        modeIcon.setAccessibilityElement(false)
        modeIcon.contentTintColor = .secondaryLabelColor
        controls.add(
            placeholder, scroll, access, modeIcon, subscriptionMode, identity, engine, unavailable, submit)
    }
    required init?(coder: NSCoder) { nil }

    private static let manageID = "action:manage"

    @objc private func connect() {
        if let connection = model.connection {
            if let action = connection.state.recovery { connection.send(.recover(action)) }
        } else {
            openAccounts()
        }
    }
    @objc private func submitMessage() {
        if model.current?.phase == .streaming { model.perform(.stop) } else { send() }
    }

    private func refreshChoices(_ value: Draft) {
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
        identity.isEnabled = model.selected == nil
        identity.toolTip = identity.isEnabled ? "Choose account" : "This thread uses \(identity.title)"
        let provider = value.identity.provider
        let icon = HarnessSymbol(provider: provider)?.rawValue ?? "cpu"
        let options = (model.account?.models ?? []).map { ComboOption($0, $0, symbol: icon, section: provider) }
        engine.update(options, selected: value.identity.model)
        engine.toolTip = "Choose a \(provider) model"
        access.update(
            Access.allCases.map { item in
                ComboOption(
                    item.rawValue, accessTitle(item), symbol: item == .ask ? "checkmark.shield" : "eye",
                    section: "Access")
            }, selected: value.access.rawValue)
        access.toolTip = "Access for the next message — \(accessTitle(value.access))"
        let fixedMode = model.connection?.state.subscription == true
        access.isHidden = fixedMode
        subscriptionMode.isHidden = !fixedMode
        modeIcon.isHidden = !fixedMode
        if let live = model.connection?.state {
            engine.isEnabled = false
            engine.toolTip = "Model selected by \(live.provider)"
            access.isEnabled = live.canChooseAccess && model.selected == nil && !live.locked
            identity.isEnabled = model.selected == nil && !live.locked
            if live.subscription {
                let edits = value.access == .ask
                subscriptionMode.setAccessibilityLabel(accessTitle(value.access))
                modeIcon.image = access.image
                subscriptionMode.toolTip =
                    edits
                    ? "Read and edit the trusted project on this Mac with approval"
                    : "Isolated chat on this Mac, without project files or commands"
                identity.toolTip = "\(live.subscriptionName) subscription on this Mac"
            }
        }
    }

    private func accessTitle(_ value: Access) -> String {
        if model.connection?.state.subscription == true {
            return value == .ask ? "Project Coding" : "Local Chat"
        }
        return model.connection != nil && value == .ask ? "Read and edit" : value.rawValue
    }

    func refresh() {
        let key = DraftKey(project: model.project, thread: model.selected, scope: model.updates?.scope)
        let value = model.draft
        if previousKey != key || (!editor.hasMarkedText() && editor.string != value.text) {
            if let previousKey { selections[previousKey] = editor.selectedRange() }
            editor.breakUndoCoalescing()
            if previousKey == key { undoHistory.removeValue(forKey: key) }
            previousKey = key
            editor.string = value.text
            let count = (value.text as NSString).length
            let range = selections[key] ?? NSRange(location: count, length: 0)
            editor.setSelectedRange(NSMaxRange(range) <= count ? range : NSRange(location: count, length: 0))
            editor.scrollRangeToVisible(editor.selectedRange())
            updateHeight()
        }
        placeholder.stringValue = model.selected == nil ? "Describe a task or ask a question…" : "Ask a follow-up…"
        refreshChoices(value)
        if let live = model.connection?.state {
            editor.isEditable = !live.locked
            unavailable.isHidden = live.notice == nil
            unavailable.isEnabled = live.recovery != nil && !live.locked
            unavailable.title = live.notice ?? ""
            unavailable.lineBreakMode = .byTruncatingTail
            if !live.coding && model.selected == nil {
                placeholder.stringValue = "Ask a question in an isolated chat…"
            }
        } else {
            unavailable.isHidden = model.available
            unavailable.title = "Connect \(identity.title) on \(value.identity.host.rawValue) in Accounts"
        }
        unavailable.toolTip = unavailable.title
        unavailable.setAccessibilityLabel(unavailable.title)
        updateHeight()
        updateSubmit()
        needsLayout = true
    }

    private func updateSubmit() {
        placeholder.isHidden = !editor.string.isEmpty
        let phase = model.current?.phase ?? .idle
        let running = phase == .streaming
        let ready =
            phase.canSend && model.available
            && !editor.string.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        if let live = model.connection?.state {
            submit.isEnabled = !live.locked && (running ? live.canStop : (ready && live.canSend))
        } else {
            submit.isEnabled = running || ready
        }
        let symbol = running ? stopIcon : sendIcon
        if submit.image !== symbol { submit.image = symbol }
        submit.toolTip =
            running
            ? Shortcut.stop.help("Stop")
            : (phase.canSend ? "Send  " + Shortcut.send.description : "Respond to the pending request first")
        submit.setAccessibilityLabel(running ? "Stop" : "Send")
    }

    func send() {
        guard !editor.hasMarkedText() else { return }
        let key = previousKey
        let hasInput = !model.draft.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        model.perform(.send)
        if hasInput, model.draft.text.isEmpty, let key {
            undoHistory.removeValue(forKey: key)
            selections.removeValue(forKey: key)
        }
        window?.makeFirstResponder(editor)
    }

    func undoManager(for view: NSTextView) -> UndoManager? {
        guard let previousKey else { return nil }
        if let manager = undoHistory[previousKey] { return manager }
        let manager = UndoManager()
        manager.levelsOfUndo = 80
        undoHistory[previousKey] = manager
        return manager
    }

    func textDidChange(_ notification: Notification) {
        let text = editor.string
        let changed = model.selected != nil && model.draft.text.isEmpty != text.isEmpty
        model.draft.text = text
        if changed { draftPresenceChanged() }
        updateSubmit()
        updateHeight()
    }

    func textView(_ textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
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

    private func updateHeight() {
        guard scroll.bounds.width > 1, let manager = editor.layoutManager, let container = editor.textContainer
        else { return }
        manager.ensureLayout(for: container)
        let used = max(manager.usedRect(for: container).height, manager.extraLineFragmentRect.maxY)
        let next = max(104, min(212, ceil(used) + 66)) + (unavailable.isHidden ? 0 : 28)
        if height != next {
            height = next
            heightChanged()
        }
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        material.frame = bounds
        controls.frame = material.bounds
        placeholder.place(14, 14, w - 28, 20)
        scroll.place(16, 14, w - 32, h - 64 - (unavailable.isHidden ? 0 : 28))
        editor.minSize = NSSize(width: 0, height: scroll.contentSize.height)
        editor.setFrameSize(
            NSSize(width: scroll.contentSize.width, height: max(editor.frame.height, scroll.contentSize.height)))
        if !unavailable.isHidden {
            let size = unavailable.fittingSize
            unavailable.place(12, h - 70, min(w - 24, size.width), size.height)
        }
        let value = model.draft
        let compact = w < 490
        let accessTitle =
            !access.isHidden && w < 465 && value.access == .ask
            ? (model.connection == nil ? "Ask" : "Edit") : accessTitle(value.access)
        let modelTitle = compact ? value.identity.model : "\(value.identity.provider) · \(value.identity.model)"
        if access.title != accessTitle { access.title = accessTitle }
        if engine.title != modelTitle { engine.title = modelTitle }
        let center = h - 26
        submit.place(w - 42, center - 15, 30, 30)
        let gap: CGFloat = compact ? 3 : 8
        let accountWidth = min(ceil(identity.fittingSize.width), w * 0.25)
        let accessWidth = min(ceil(access.fittingSize.width), w * 0.32)
        let available = submit.frame.minX - 12 - 3 * gap
        let modelWidth = min(ceil(engine.fittingSize.width), available - accountWidth - accessWidth)
        engine.place(submit.frame.minX - gap - modelWidth, center - 13, modelWidth, 26)
        identity.place(engine.frame.minX - gap - accountWidth, center - 13, accountWidth, 26)
        access.place(12, center - 13, accessWidth, 26)
        if !subscriptionMode.isHidden {
            let space = max(0, identity.frame.minX - gap - 40)
            let full =
                ceil(
                    (accessTitle as NSString).size(withAttributes: [
                        .font: subscriptionMode.font ?? NSFont.systemFont(ofSize: 12)
                    ]).width) + 4
            let short = value.access == .ask ? "Coding" : "Chat"
            let title = full <= space ? accessTitle : short
            if subscriptionMode.stringValue != title { subscriptionMode.stringValue = title }
            modeIcon.place(19, center - 8, 16, 16)
            subscriptionMode.place(40, center - 8, min(space, ceil(subscriptionMode.fittingSize.width)), 17)
        }
        updateHeight()
    }
}
