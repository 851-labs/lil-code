import AppKit
import LilCodeUI

package final class Content: Surface {
    package let palette = CommandPalette()
    package let model: ConversationModel
    let sidebar: Sidebar
    let preferences: DisplayPreferences
    package let motion = PanelMotion()
    let actions = SidebarActions()
    let actionView: NSView
    private(set) var history: NavigationHistory<Composer.DraftKey>
    private let center = Surface(.windowBackgroundColor)
    package var openSettings: (SettingsSection) -> Void = { _ in }
    package var onModelChange: () -> Void = {}
    private var previousWidth: CGFloat = 0
    package let composer: Composer
    let context: ContextBar
    package let transcript = Transcript()
    private(set) var inspectorButton: ToolbarPanelButton?
    private lazy var inspectorToggle: ToolbarPanelButton = {
        let button = ChangesView.makeToggle()
        button.invoke = { [weak self] in self?.toggleChanges() }
        return button
    }()
    private(set) var changes: ChangesView?
    private let changeSelection = ChangesView.Selection()
    private var prefersSidebar = true
    private(set) var reviewing = false
    private let projectTitle = label("", 14, .secondaryLabelColor)
    private let titleSeparator = label("/", 14, .secondaryLabelColor)
    private let header = label("", 14, .labelColor, .medium)
    let toolbarTitle = ToolbarTitle()
    private let heading = label("What should we work on?", 29, .labelColor, .semibold)
    let divider = PanelDivider(.leading)
    private var inspectorWidth: CGFloat?
    private var openInspectorWidth: CGFloat = 300
    private var sidebarWidth = Sidebar.defaultWidth
    private var openSidebarWidth = Sidebar.defaultWidth
    let backdrop = ToolbarBackdrop()
    private var previous: Composer.DraftKey?
    private var previousProfile: ConnectedState.Profile?
    private let output = TranscriptRefresh()

    package init(model: ConversationModel, preferences: DisplayPreferences = DisplayPreferences()) {
        actionView = actions.glassView()
        self.model = model
        history = NavigationHistory(
            Composer.DraftKey(model))
        sidebar = Sidebar(model: model)
        self.preferences = preferences
        composer = Composer(model: model)
        context = ContextBar(model: model, preferences: preferences)
        super.init()
        heading.alignment = .center
        projectTitle.lineBreakMode = .byTruncatingMiddle
        titleSeparator.setAccessibilityElement(false)
        header.allowsExpansionToolTips = true
        toolbarTitle.add(projectTitle, titleSeparator, header)
        toolbarTitle.arrange = { [weak self] frame in self?.layoutTitles(in: frame) }
        add(
            center, sidebar, transcript, backdrop, heading, context, composer,
            toolbarTitle, divider, sidebar.toggle, actionView, palette)
        backdrop.track(transcript.scroll)
        actions.search = { [weak self] in self?.toggleCommands() }
        actions.compose = { [weak self] in self?.startDraft() }
        sidebar.newThread.invoke = actions.compose
        motion.changed = { [weak self] in
            guard let self else { return }
            if window?.contentView === self { (window as? AppWindow)?.positionActions(at: actionsX) }
            needsLayout = true
        }
        composer.openAccounts = { [weak self] in self?.openSettings(.accounts) }
        sidebar.timestampChanged = { [weak preferences] in preferences?.showTimestamps = $0 }
        applyPreferences()
        composer.heightChanged = { [weak self] in self?.needsLayout = true }
        composer.draftPresenceChanged = { [weak sidebar] in sidebar?.update() }
        divider.resize = { [weak self] width in
            guard let self else { return }
            sidebarWidth = min(390, max(220, min(bounds.width - motion.value.y - 478, width)))
            adjustPanels(animated: false)
        }
        divider.reset = { [weak self] in
            self?.sidebarWidth = Sidebar.defaultWidth
            self?.adjustPanels(animated: true)
        }
        sidebar.toggle.invoke = { [weak self] in self?.toggleSidebar() }
        sidebar.revealRequest = { [weak self] in self?.transcript.toLatest() }
        context.focusEditor = { [weak self] in self?.focusComposer() }
        sidebar.focusEditor = { [weak self] in
            guard let self else { return }
            window?.makeFirstResponder(composer.editor)
        }
        model.changed = { [weak self] in
            self?.refresh()
            self?.onModelChange()
        }
        model.outputChanged = { [weak self] id in
            guard let self, id == model.selected else { return }
            output.schedule(in: self)
        }
        refresh()
    }
    required init?(coder: NSCoder) { nil }
    package override var mouseDownCanMoveWindow: Bool { false }

    fileprivate var windowTitle: String {
        let prefix = projectTitle.stringValue.isEmpty ? "" : "\(projectTitle.stringValue) / "
        return "\(prefix)\(header.stringValue) — \(AppEdition.current.name)"
    }

    func refresh() {
        output.cancel()
        let thread = model.current
        let key = Composer.DraftKey(model)
        let switched = key != previous
        let previousThread = previous?.thread
        let wasFresh = previousThread == nil
        let profile = model.connection?.state.profile
        let sameProfile = profile != nil && previousProfile == profile
        if previous?.scope != key.scope || previousProfile != profile
            || (!sameProfile && previous?.connected != key.connected)
        {
            history = NavigationHistory(key)
            changeSelection.fileByThread.removeAll()
        } else if switched {
            if (sameProfile || key.thread == nil) && history.current.thread == key.thread {
                history.replaceCurrent(key)
            } else {
                history.visit(key)
            }
        }
        previous = key
        previousProfile = profile
        header.stringValue = thread?.title ?? "New Thread"
        projectTitle.stringValue = model.hasProject ? model.project : ""
        projectTitle.toolTip = model.hasProject ? model.connection?.state.projectPath : nil
        projectTitle.setAccessibilityHelp(projectTitle.toolTip)
        if model.connection == nil, CommandLine.arguments.contains("--simulate") {
            header.stringValue += " · Simulation"
        }
        header.textColor = thread == nil ? .secondaryLabelColor : .labelColor
        if let window, window.contentView === self, window.title != windowTitle { window.title = windowTitle }
        heading.isHidden = thread != nil
        // AppKit uses the scroll view beneath the title to locate the pane's
        // edges. Removing it on a new draft frosts the entire window toolbar.
        transcript.canvas.isHidden = thread == nil
        transcript.scroll.setAccessibilityElement(thread != nil)
        updateInspector(for: thread)
        sidebar.update()
        composer.refresh()
        context.refresh()
        updateTranscript()
        if let id = thread?.id {
            transcript.footer.onDecision = { [weak self] request, allowed in
                self?.model.perform(.respond(id, request, allowed))
                self?.focusComposer()
            }
            transcript.footer.onRetry = { [weak self] in
                self?.model.perform(.retry(id))
                self?.focusComposer()
            }
        }
        needsLayout = true
        // Hydrating the same row must not steal focus from an arrow-key
        // selection or a control the user reached during the read.
        if switched && !(sameProfile && previousThread == key.thread && key.thread != nil) {
            let oldY = composer.frame.midY
            layoutSubtreeIfNeeded()
            if wasFresh != (thread == nil), window?.isVisible == true,
                !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
            {
                let slide = CABasicAnimation(keyPath: "transform.translation.y")
                slide.fromValue = oldY - composer.frame.midY
                slide.toValue = 0
                slide.timingFunction = CAMediaTimingFunction(name: .easeOut)
                slide.duration = 0.19
                for view in [composer, context] where !view.isHidden { view.layer?.add(slide, forKey: "slide") }
                if thread == nil { heading.fadeIn() }
            }
            window?.makeFirstResponder(composer.editor)
        }
    }

    func startDraft() {
        palette.dismiss()
        model.perform(.newThread)
        focusComposer()
    }

    func navigate(_ delta: Int) {
        guard let destination = history.move(delta) else { return }
        if let id = destination.thread {
            model.perform(.select(id))
        } else {
            model.perform(.newThread)
        }
        focusComposer()
    }

    private func focusComposer() {
        window?.makeFirstResponder(composer.editor)
    }
    fileprivate func updateTranscript() {
        let identity = model.current?.submitted?.identity ?? model.draft.identity
        let account = model.account?.name ?? "Unknown account"
        let agent: String
        if let live = model.connection?.state, live.subscription {
            agent = "\(live.subscriptionName) on this Mac"
        } else {
            agent = "\(identity.provider) · \(account) on \(identity.host.rawValue)"
        }
        let available: Bool
        if case .failed = model.current?.phase {
            available = model.canRetry
        } else {
            available = model.connection?.state.canDecide ?? model.available
        }
        transcript.show(model.current, agent: agent, available: available)
    }

    private func applyPreferences() {
        let display = preferences.observe { [weak self] in self?.applyPreferences() }
        context.refresh()
        sidebar.list.animationsEnabled = display.animations
        changes?.list.animationsEnabled = display.animations
        sidebar.showTimestamps = display.timestamps
        if !display.animations { motion.finish() }
    }

    private var panelSizes: CGPoint {
        let w = bounds.width
        // Reserve space for a readable editor and keep a manual width across
        // hides and temporary window contractions. Compact windows swap panes.
        let reserve: CGFloat = reviewing ? 300 : 0
        let left = prefersSidebar && w - reserve >= 698 ? min(sidebarWidth, w - reserve - 478) : 0
        let ideal = inspectorWidth ?? max(300, min(408, (w * 0.3).rounded()))
        let available = w - left - (left == 0 ? 460 : 478)
        let right = reviewing ? max(280, min(ideal, available)) : 0
        return CGPoint(x: left, y: right)
    }

    // Keep the glass button in the window after its first use. Reattaching
    // it rebuilds the native control during every New Thread transition.
    // The inspector and its contents still belong to the open conversation.
    private func updateInspector(for thread: Conversation?) {
        if let thread {
            if inspectorButton == nil {
                inspectorButton = inspectorToggle
                if inspectorToggle.superview == nil {
                    addSubview(inspectorToggle, positioned: .below, relativeTo: palette)
                }
                inspectorToggle.isHidden = false
                updateToolbarControls()
            }
            if reviewing { changes?.show(thread) }
            return
        }
        guard let inspectorButton else { return }
        inspectorButton.isHidden = true
        self.inspectorButton = nil
        changes?.title.removeFromSuperview()
        changes?.divider.removeFromSuperview()
        changes?.removeFromSuperview()
        changes = nil
        reviewing = false
        updateToolbarControls()
        motion.move(to: panelSizes, in: self, animated: false)
    }

    private func mountInspector(_ toggle: ToolbarPanelButton) {
        let inspector = ChangesView(selection: changeSelection, toggle: toggle)
        changes = inspector
        inspector.list.animationsEnabled = preferences.panelAnimations
        inspector.divider.resize = { [weak self] width in
            guard let self, reviewing else { return }
            let left = panelSizes.x
            inspectorWidth = max(280, min(width, bounds.width - left - (left == 0 ? 460 : 478)))
            adjustPanels(animated: false)
        }
        inspector.divider.reset = { [weak self] in
            self?.inspectorWidth = nil
            self?.adjustPanels(animated: true)
        }
        inspector.title.removeFromSuperview()
        toolbarTitle.add(inspector.title)
        addSubview(inspector, positioned: .above, relativeTo: composer)
        addSubview(inspector.divider, positioned: .below, relativeTo: toggle)
        updateToolbarControls()
    }

    fileprivate func updateToolbarControls() {
        guard let window = window as? AppWindow, window.contentView === self else { return }
        window.toolbarControls = [sidebar.toggle, actionView, divider, palette]
        if let inspectorButton { window.toolbarControls.append(inspectorButton) }
        if let changes {
            if backdrop.usesSystemScrollEdge { changes.backdrop.useSystemScrollEdge() }
            window.toolbarControls.append(changes.divider)
        }
    }

    package func toggleChanges() {
        guard let inspectorButton, let thread = model.current else { return }
        if changes == nil { mountInspector(inspectorButton) }
        reviewing.toggle()
        if reviewing { changes?.show(thread) }
        adjustPanels(animated: true)
    }
    func toggleSidebar() {
        prefersSidebar = panelSizes.x == 0
        if prefersSidebar && panelSizes.x == 0 { reviewing = false }
        adjustPanels(animated: true)
    }
    private func adjustPanels(animated: Bool) {
        motion.move(to: panelSizes, in: self, animated: animated && preferences.panelAnimations)
        needsLayout = true
        layoutSubtreeIfNeeded()
    }
    // Stop beside the fixed toggle when there isn't room for the trailing inset.
    private var actionsX: CGFloat { max(140, motion.value.x.rounded() - 8 - SidebarActions.width) }

    package override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil {
            motion.finish()
            output.cancel()
        }
        super.viewWillMove(toWindow: newWindow)
    }

    private func layoutTitles(in area: CGRect) {
        // The window already aligned this area. Rounding again inside a
        // half-point toolbar origin moves the labels toward the inspector.
        func place(_ label: NSTextField, at x: CGFloat, width: CGFloat) {
            let frame = CGRect(x: x, y: area.minY, width: max(0, width), height: area.height)
            if label.frame != frame { label.frame = frame }
        }

        let width = motion.value.y.rounded()
        let split = area.maxX - width
        let end = inspectorButton == nil ? area.maxX - 14 : min(split - 14, area.maxX - 60)
        let gap: CGFloat = 8
        let slash = ceil(titleSeparator.fittingSize.width)
        let space = end - area.minX - slash - 2 * gap
        var x = area.minX
        projectTitle.isHidden = projectTitle.stringValue.isEmpty || space < 72
        titleSeparator.isHidden = projectTitle.isHidden
        if !projectTitle.isHidden {
            // Keep more room for the chat when both names need truncation.
            let limit = max(floor(space * 0.4), space - ceil(header.fittingSize.width))
            place(projectTitle, at: x, width: min(ceil(projectTitle.fittingSize.width), limit))
            place(titleSeparator, at: projectTitle.frame.maxX + gap, width: slash)
            x = titleSeparator.frame.maxX + gap
        }
        place(header, at: x, width: end - x)
        guard let changes else { return }
        changes.title.isHidden = width <= 76
        place(changes.title, at: split + 16, width: width - 76)
    }

    package override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        guard w > 0 else { return }
        if previousWidth != w || inLiveResize {
            previousWidth = w
            motion.move(to: panelSizes, in: self, animated: false)
        }
        let left = motion.value.x.rounded()
        let right = motion.value.y.rounded()
        let main = w - left - right
        if motion.target.x > 0 { openSidebarWidth = motion.target.x }
        let fullLeft = max(left, openSidebarWidth)
        if motion.target.y > 0 { openInspectorWidth = motion.target.y }
        let fullRight = max(right, openInspectorWidth)
        center.place(left, 0, main, h)
        sidebar.isHidden = left == 0
        sidebar.place(left - fullLeft, 0, fullLeft, h)
        divider.isHidden = left == 0
        divider.place(left - 4, 0, 8, h)
        let bar = ToolbarLayout(in: window)
        if actionView.superview === self {
            bar.position(sidebar.toggle, x: 96)
            bar.position(actionView, x: actionsX, width: SidebarActions.width)
        }
        if let changes {
            changes.isHidden = right == 0
            changes.place(w - right, 0, fullRight, h)
            changes.divider.isHidden = right == 0
            changes.divider.place(w - right - 4, 0, 8, h)
        }
        if let inspectorButton { bar.position(inspectorButton, x: w - 48) }
        let fresh = model.selected == nil
        let offset = max(left + 14, actionsX + SidebarActions.width + 12)
        toolbarTitle.position(
            CGRect(x: offset, y: bar.midY - 10, width: max(0, w - offset), height: 22), in: self)
        backdrop.separator.endsAtSplitter = right > 0
        backdrop.place(left, 0, main, bar.height)
        // Slide the same editor between New Thread and the transcript
        // without reflowing the text or rebuilding its controls.
        let width = min(main - 68, Transcript.columnWidth)
        let x = left + (main - width) / 2
        let replyY = h - composer.height - 20
        let y = fresh ? (h - composer.height) / 2 + 17 : replyY
        composer.place(x, y, width, composer.height)
        transcript.toolbarHeight = bar.height
        // The empty scroll view still anchors the toolbar on New Thread.
        // Keep its reading height so the next reply mounts the right number
        // of rows on the first pass, before the composer slides into place.
        transcript.place(left, 0, main, replyY - 6)
        if fresh {
            context.place(x, composer.frame.maxY + 7, width, 29)
            heading.place(x, y - 70, width, 44)
        }
        palette.frame = bounds
    }
}

/// Consume the latest output once at the next display update. A hidden
/// window has no display clock, so let its current event finish instead.
@MainActor private final class TranscriptRefresh: NSObject {
    private weak var content: Content?
    private var link: CADisplayLink?
    private var pending: Task<Void, Never>?

    func schedule(in content: Content) {
        guard self.content == nil else { return }
        self.content = content
        if content.window?.isVisible == true {
            let timer = content.displayLink(target: self, selector: #selector(fire))
            link = timer
            timer.add(to: .main, forMode: .common)
        } else {
            pending = Task { [weak self] in
                if !Task.isCancelled { self?.fire() }
            }
        }
    }

    @objc private func fire() {
        let target = content
        // A hidden window renders inside the pending task. Cancelling that
        // task here also cancels the highlighter for the reply being drawn.
        clear()
        target?.updateTranscript()
    }

    func cancel() {
        pending?.cancel()
        clear()
    }

    private func clear() {
        link?.invalidate()
        link = nil
        pending = nil
        content = nil
    }
}

@MainActor package func makeWindow(content: Content, size: CGSize) -> NSWindow {
    let window = AppWindow(
        contentRect: NSRect(origin: .zero, size: size),
        styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
        backing: .buffered, defer: false)
    window.title = content.windowTitle
    window.configureToolbar(
        "LilCode", title: content.toolbarTitle, backdrops: [content.backdrop],
        navigation: (content.actionView, .toggle(content.sidebar.toggle)))
    window.isReleasedWhenClosed = false
    window.minSize = CGSize(width: 760, height: 540)
    window.contentView = content
    content.updateToolbarControls()
    window.initialFirstResponder = content.composer.editor
    window.layoutIfNeeded()
    content.needsLayout = true
    content.layoutSubtreeIfNeeded()
    return window
}
