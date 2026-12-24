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
    private var renderedPrimary: ComposerPrimary?
    private var renderedNotice: ComposerNotice?
    private let model: ConversationModel
    private var previousKey: DraftKey?
    private var previousFreshIdentity: UUID?

    private var renderedChoices: ComposerChoices?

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

    private var selections: [DraftKey: NSRange] = [:]
    private var undoHistory: [DraftKey: UndoManager] = [:]
    package var openAccounts: () -> Void = {}
    package var heightChanged: () -> Void = {}
    var draftPresenceChanged: () -> Void = {}
    package private(set) var height: CGFloat = 104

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
        identity.onSelect = { [weak self] id in
            guard let self, let menu = renderedChoices?.harness, previousKey == self.model.draftKey else { return }
            self.model.chooseHarness(id, from: menu, openAccounts: openAccounts)
        }
        identity.lineBreakMode = .byTruncatingMiddle
        connecting.toolTip = "You can type now. Send when the account is ready."
        connecting.setAccessibilityHelp(connecting.toolTip)
        progress.style = .spinning
        progress.controlSize = .small
        progress.isDisplayedWhenStopped = false
        progress.setAccessibilityElement(false)
        engine.onSelect = { [weak model] in model?.perform(.model($0)) }
        unavailable.invoke = { [weak self] in
            guard let self, let renderedNotice, previousKey == self.model.draftKey else { return }
            self.model.followComposerNotice(renderedNotice, openAccounts: self.openAccounts)
        }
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

    private func renderChoices(_ next: ComposerChoices) {
        let previous = renderedChoices
        renderedChoices = next
        if previous == nil || previous?.access != next.access {
            access.isHidden = next.access == nil
            access.isEnabled = next.access?.enabled == true
            lock.isHidden = next.access != nil
            noProject.isHidden = next.access != nil
            if let value = next.access {
                if previous?.access?.levels != value.levels || access.selectedID != value.selected.rawValue {
                    access.update(value.options, selected: value.selected.rawValue)
                }
                access.toolTip = value.help
                access.setAccessibilityHelp(value.help)
            } else {
                access.dismiss()
            }
        }
        if previous == nil || previous?.engine != next.engine {
            engine.isHidden = next.engine == nil
            engine.isEnabled = next.engine?.enabled == true
            if let value = next.engine {
                engine.update(value.options, selected: value.selected)
                engine.toolTip = value.help
            }
        }

        let harness = next.harness
        if harness.connectingTo != nil && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
            progress.startAnimation(nil)
        } else {
            progress.stopAnimation(nil)
        }
        guard previous?.harness != harness else { return }
        identity.isEnabled = harness.enabled
        identity.isHidden = harness.connectingTo != nil
        connecting.isHidden = harness.connectingTo == nil
        if let provider = harness.connectingTo {
            identity.dismiss()
            connecting.stringValue = "Connecting to \(provider)…"
        } else {
            identity.renderHarness(harness)
        }
    }

    package func refresh() {
        let value = model.composerEditor
        let key = value.key
        let draftIdentity = value.freshIdentity
        // An intentional in-place change can retain the native text editor.
        // Equal text alone is never evidence that two drafts are the same.
        if let draftIdentity, draftIdentity == previousFreshIdentity, let pending = previousKey,
            key.continuesDraft(from: pending),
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
        let prompt = value.prompt
        if placeholder.stringValue != prompt {
            placeholder.stringValue = prompt
            editor.setAccessibilityPlaceholderValue(prompt)
        }
        renderChoices(model.composerChoices)
        // Assigning isEditable can synchronously update the system input
        // context, even when switching between two editable conversations.
        if editor.isEditable != value.editable { editor.isEditable = value.editable }
        renderedNotice = value.notice
        unavailable.renderNotice(value.notice)
        updateHeight()
        updateSubmit()
        needsLayout = true
    }

    private func updateSubmit() {
        placeholder.isHidden = !editor.string.isEmpty
        let value = model.primaryButton(for: editor.string)
        guard value != renderedPrimary else { return }
        renderedPrimary = value
        submit.renderPrimary(
            value, send: { [weak self] in self?.send() }, stop: { [weak model] in model?.perform(.stop) })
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
        guard let renderedNotice else { return 0 }
        return renderedNotice.inline ? 20 : 28
    }

    private func updateHeight() {
        guard scroll.bounds.width > 1, let manager = editor.layoutManager, let container = editor.textContainer
        else { return }
        manager.ensureLayout(for: container)
        let used = max(manager.usedRect(for: container).height, manager.extraLineFragmentRect.maxY)
        // A one-line message and a connection notice fit in the resting
        // composer. Keep the insertion point still while the server connects.
        let minimum: CGFloat = renderedNotice?.inline == false ? 104 + noticeHeight : 104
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
        let compact = w < 490
        let center = h - 26
        submit.place(w - 42, center - 15, 30, 30)
        let gap: CGFloat = compact ? 3 : 8
        let leading: CGFloat
        if let menu = renderedChoices?.access {
            let title = menu.title(compact: compact || !engine.isHidden && w < 560)
            if access.title != title { access.title = title }
            access.place(12, center - 13, accessWidth.measure(access), 26)
            leading = access.frame.maxX + gap
        } else {
            lock.place(16, center - 8, 16, 16)
            noProject.place(36, center - 8, ceil(noProject.fittingSize.width), 17)
            leading = noProject.frame.maxX + gap
        }
        var trailing = submit.frame.minX - gap
        if let menu = renderedChoices?.engine {
            let title = menu.title(compact: compact)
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

extension ComboBox {
    func renderHarness(_ menu: HarnessMenu) {
        let choices = menu.items.map(\.option)
        // Never change which billing source Return will select in an open menu.
        if options != choices { dismiss() }
        if options != choices || selectedID != menu.selected {
            update(choices, selected: menu.selected)
        }
        if let value = menu.title, title != value { title = value }
        image = menu.icon.flatMap { symbolImage(named: $0) }
        toolTip = menu.toolTip
        setAccessibilityValue(menu.description)
        setAccessibilityHelp(menu.help)
    }
}
