import AppKit
import LilCodeUI

/// The menu keeps the complete item names, even when a narrow composer needs a shorter title.
extension NSPopUpButton {
    fileprivate func displayValue(_ value: String) {
        guard title != value else { return }
        (cell as? NSPopUpButtonCell)?.menuItem = NSMenuItem(title: value, action: nil, keyEquivalent: "")
    }
}

final class Composer: Surface, NSTextViewDelegate {
    let editor = NSTextView()
    private lazy var scroll = scrollView(editor)
    let material: NSView
    let controls = Surface()
    private let placeholder = NSTextField(labelWithString: "")
    private let access = NSPopUpButton(frame: .zero, pullsDown: false)
    private let identity = NSPopUpButton(frame: .zero, pullsDown: false)
    private let engine = NSPopUpButton(frame: .zero, pullsDown: false)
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
        for (button, name) in [(access, "Access"), (identity, "Account"), (engine, "Model")] {
            button.usesItemFromMenu = false
            button.target = self
            button.action = #selector(choose(_:))
            button.setAccessibilityLabel(name)
        }
        access.addItems(withTitles: Access.allCases.map(\.rawValue))
        for account in model.accounts { identity.addItem(withTitle: account.name) }
        identity.menu?.addItem(.separator())
        identity.addItem(withTitle: "Manage Accounts…")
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
        controls.add(placeholder, scroll, access, identity, engine, unavailable, submit)
    }
    required init?(coder: NSCoder) { nil }

    @objc private func choose(_ sender: NSPopUpButton) {
        let index = sender.indexOfSelectedItem
        if sender === identity {
            guard model.selected == nil else { return }
            if model.accounts.indices.contains(index) {
                model.perform(.account(model.accounts[index].id))
            } else if index == identity.numberOfItems - 1 {
                selectAccount()
                openAccounts()
            }
        } else if sender === engine, let title = sender.titleOfSelectedItem {
            model.perform(.model(title))
        } else if sender === access, Access.allCases.indices.contains(index) {
            model.perform(.access(Access.allCases[index]))
        }
    }
    @objc private func connect() { openAccounts() }
    @objc private func submitMessage() {
        if model.current?.phase == .streaming { model.perform(.stop) } else { send() }
    }

    private func selectAccount() {
        let value = model.draft.identity
        for (i, account) in model.accounts.enumerated() {
            let info = account.connected.contains(value.host) ? "" : " · Disconnected"
            identity.item(at: i)?.subtitle = account.provider + info
        }
        identity.selectItem(at: model.accounts.firstIndex { $0.id == value.accountID } ?? -1)
        identity.displayValue(model.account?.name ?? "Unavailable")
    }

    func refresh() {
        let key = DraftKey(project: model.project, thread: model.selected)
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
        selectAccount()
        identity.isEnabled = model.selected == nil
        identity.toolTip = identity.isEnabled ? "Choose account" : "This thread uses \(identity.title)"
        let options = model.account?.models ?? []
        if engine.itemTitles != options {
            engine.removeAllItems()
            engine.addItems(withTitles: options)
            for item in engine.itemArray { item.subtitle = value.identity.provider }
        }
        engine.selectItem(withTitle: value.identity.model)
        engine.toolTip = "Choose a \(value.identity.provider) model"
        access.selectItem(withTitle: value.access.rawValue)
        access.toolTip = "Access for the next message — \(value.access.rawValue)"
        unavailable.isHidden = model.available
        unavailable.title = "Connect \(identity.title) on \(value.identity.host.rawValue) in Accounts"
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
        submit.isEnabled = running || ready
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
        let next = max(104, min(212, ceil(used) + 66)) + (model.available ? 0 : 28)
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
        scroll.place(16, 14, w - 32, h - 64 - (model.available ? 0 : 28))
        editor.minSize = NSSize(width: 0, height: scroll.contentSize.height)
        editor.setFrameSize(
            NSSize(width: scroll.contentSize.width, height: max(editor.frame.height, scroll.contentSize.height)))
        if !unavailable.isHidden {
            let size = unavailable.fittingSize
            unavailable.place(12, h - 70, min(w - 24, size.width), size.height)
        }
        let value = model.draft
        let compact = w < 490
        access.displayValue(w < 425 && value.access == .ask ? "Ask" : value.access.rawValue)
        engine.displayValue(
            compact ? value.identity.model : "\(value.identity.provider) · \(value.identity.model)")
        let center = h - 26
        submit.place(w - 42, center - 15, 30, 30)
        let gap: CGFloat = compact ? 5 : 8
        let available = submit.frame.minX - 12 - 3 * gap
        let modelSize = engine.fittingSize
        let accountSize = identity.fittingSize
        let accessSize = access.fittingSize
        let accountWidth = ceil(accountSize.width)
        let accessWidth = ceil(accessSize.width)
        let modelWidth = min(ceil(modelSize.width), available - accountWidth - min(85, accessWidth))
        engine.place(
            submit.frame.minX - gap - modelWidth, center - modelSize.height / 2, modelWidth, modelSize.height)
        identity.place(
            engine.frame.minX - gap - accountWidth, center - accountSize.height / 2,
            accountWidth, accountSize.height)
        access.place(
            12, center - accessSize.height / 2, min(identity.frame.minX - 12 - gap, accessWidth),
            accessSize.height)
        updateHeight()
    }
}

/// The location is a draft choice. Once sent it becomes a read-only part of the thread.
final class ContextBar: Surface {
    private let project = NSPopUpButton(frame: .zero, pullsDown: false)
    private let host = NSPopUpButton(frame: .zero, pullsDown: false)
    private let location = NSSegmentedControl(
        labels: Location.allCases.map(\.rawValue), trackingMode: .selectOne, target: nil, action: nil)
    private let branch = ContextLabel("Branch")
    private let fixedProject = ContextLabel("Project")
    private let fixedLocation = ContextLabel("Location")
    private let fixedHost = ContextLabel("Host")
    private let model: ConversationModel

    init(model: ConversationModel) {
        self.model = model
        super.init()
        project.addItems(withTitles: model.projects)
        host.addItems(withTitles: Host.allCases.map(\.rawValue))
        for item in project.itemArray {
            item.image = NSImage(systemSymbolName: "folder", accessibilityDescription: nil)
        }
        for (choice, item) in zip(Host.allCases, host.itemArray) {
            item.image = NSImage(
                systemSymbolName: choice == .mac ? "laptopcomputer" : "macmini", accessibilityDescription: nil)
        }
        for (control, title) in [(project as NSControl, "Project"), (host, "Host"), (location, "Location")] {
            control.target = self
            control.action = #selector(choose(_:))
            control.setAccessibilityLabel(title)
        }
        project.isBordered = false
        host.isBordered = false
        project.toolTip = "Choose a project"
        host.toolTip = "Choose a host"
        location.toolTip = "Choose Local or New Worktree"
        location.setToolTip("Use the current checkout", forSegment: 0)
        location.setToolTip("Start in a new worktree", forSegment: 1)
        add(project, branch, location, host, fixedProject, fixedLocation, fixedHost)
    }
    required init?(coder: NSCoder) { nil }

    @objc private func choose(_ sender: NSControl) {
        guard model.selected == nil else { return }
        if sender === project, let name = project.titleOfSelectedItem {
            model.perform(.new(name))
        } else if sender === host, Host.allCases.indices.contains(host.indexOfSelectedItem) {
            model.perform(.host(Host.allCases[host.indexOfSelectedItem]))
        } else if sender === location, Location.allCases.indices.contains(location.selectedSegment) {
            model.perform(.location(Location.allCases[location.selectedSegment]))
        }
    }

    func refresh() {
        let active = model.current
        let draft = model.draft
        project.selectItem(withTitle: model.project)
        host.selectItem(withTitle: draft.identity.host.rawValue)
        location.selectedSegment = Location.allCases.firstIndex(of: draft.location) ?? -1
        branch.show(
            active != nil && draft.location == .worktree ? "demo" : "main", symbol: "arrow.triangle.branch")
        for control in [project as NSControl, host, location] { control.isHidden = active != nil }
        for label in [fixedProject, fixedHost, fixedLocation] { label.isHidden = active == nil }
        if let active {
            fixedProject.show(model.project, symbol: "folder")
            fixedHost.show(
                draft.identity.host.rawValue, symbol: draft.identity.host == .mac ? "laptopcomputer" : "macmini")
            fixedLocation.show(
                active.locationLabel, symbol: draft.location == .local ? "internaldrive" : "square.stack.3d.up")
        }
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let locked = model.selected != nil
        let leading: NSView = locked ? fixedProject : project
        let trailing: NSView = locked ? fixedHost : host
        let choice: NSView = locked ? fixedLocation : location
        let gap: CGFloat = locked ? 18 : 8
        let w = bounds.width
        let h = bounds.height
        guard w > 0, h > 0 else { return }
        let right = trailing.fittingSize
        let middle = choice.fittingSize
        let first = leading.fittingSize
        let reference = branch.fittingSize
        let hostWidth = ceil(right.width)
        let locationWidth = ceil(middle.width)
        trailing.place(w - hostWidth, (h - right.height) / 2, hostWidth, right.height)
        let startWidth = min(ceil(first.width), trailing.frame.minX - 2 * gap - locationWidth)
        leading.place(0, (h - first.height) / 2, startWidth, first.height)
        var x = leading.frame.maxX + gap
        branch.isHidden = x + ceil(reference.width) + 2 * gap + locationWidth > trailing.frame.minX
        if !branch.isHidden {
            branch.place(x, (h - reference.height) / 2, ceil(reference.width), reference.height)
            x = branch.frame.maxX + gap
        }
        choice.place(x, (h - middle.height) / 2, locationWidth, middle.height)
    }
}

/// Read-only metadata for the current thread.
private final class ContextLabel: NSStackView {
    private let icon = NSImageView()
    private let field = NSTextField(labelWithString: "")
    private let name: String

    init(_ name: String) {
        self.name = name
        super.init(frame: .zero)
        orientation = .horizontal
        alignment = .centerY
        spacing = 4
        icon.contentTintColor = .secondaryLabelColor
        icon.setAccessibilityElement(false)
        field.textColor = .secondaryLabelColor
        addArrangedSubview(icon)
        addArrangedSubview(field)
        // Hidden labels also participate in the stack's initial Auto Layout pass.
        setFrameSize(fittingSize)
    }
    required init?(coder: NSCoder) { nil }

    func show(_ value: String, symbol: String) {
        guard field.stringValue != value else { return }
        field.stringValue = value
        icon.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        toolTip = "\(name) — \(value)"
        field.setAccessibilityLabel(toolTip)
    }
}
