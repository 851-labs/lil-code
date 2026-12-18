import AppKit
import LilCodeUI

enum SettingsSection: String, CaseIterable {
    case general = "General"
    case accounts = "Accounts"
    case shortcuts = "Shortcuts"
}

@MainActor final class WindowPreferences {
    private let defaults: UserDefaults?
    var onChange: () -> Void = {}
    var panelAnimations: Bool {
        didSet {
            guard panelAnimations != oldValue else { return }
            defaults?.set(panelAnimations, forKey: "LilCode.panelAnimations")
            onChange()
        }
    }
    var showTimestamps: Bool {
        didSet {
            guard showTimestamps != oldValue else { return }
            defaults?.set(showTimestamps, forKey: "LilCode.showTimestamps")
            onChange()
        }
    }

    init(defaults: UserDefaults? = nil) {
        self.defaults = defaults
        panelAnimations = defaults?.object(forKey: "LilCode.panelAnimations") as? Bool ?? true
        showTimestamps = defaults?.object(forKey: "LilCode.showTimestamps") as? Bool ?? true
    }
}

private final class SettingsWindow: AppWindow {
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if let settings = contentView as? SettingsContent, settings.handleShortcut(event) { return true }
        return super.performKeyEquivalent(with: event)
    }

    override func cancelOperation(_ sender: Any?) { performClose(sender) }
}

@MainActor func makeSettingsWindow(content: SettingsContent) -> NSWindow {
    let window = SettingsWindow(
        contentRect: NSRect(x: 0, y: 0, width: 900, height: 612),
        styleMask: [.titled, .closable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.title = "Settings"
    window.titleVisibility = .hidden
    window.titlebarAppearsTransparent = true
    window.titlebarSeparatorStyle = .none
    window.toolbarStyle = .unified
    window.toolbar = NSToolbar(identifier: "LilCode.Settings")
    window.isReleasedWhenClosed = false
    window.isMovableByWindowBackground = true
    window.tabbingMode = .disallowed
    window.minSize = NSSize(width: 700, height: 484)
    window.contentView = content
    window.toolbarControls = [content.navigationContainer]
    window.initialFirstResponder = content.sidebar
    window.autorecalculatesKeyViewLoop = true
    content.layoutSubtreeIfNeeded()
    return window
}

final class SettingsContent: Surface {
    private let material = MaterialPane()
    private let background = Surface(.windowBackgroundColor)
    private let edge = NSBox()
    private let heading = label("", 15, .labelColor, .semibold)
    private let navigation = NSSegmentedControl()
    fileprivate let navigationContainer: NSView
    let sidebar = NavigationList<SettingsSection>("Settings sections")
    private let preferences: WindowPreferences
    private let general: SettingsGeneral
    private let accounts: AccountsView
    private let shortcuts = SettingsShortcuts()
    private let document = Surface()
    private lazy var scroll = scrollView(document)
    private var history: [SettingsSection] = [.general]
    private var position = 0
    private(set) var section: SettingsSection = .general
    override var mouseDownCanMoveWindow: Bool { true }

    init(model: ConversationModel, preferences: WindowPreferences) {
        self.preferences = preferences
        general = SettingsGeneral(model: model, preferences: preferences)
        accounts = AccountsView(model: model)
        if #available(macOS 26, *) {
            let glass = NSGlassEffectView()
            glass.cornerRadius = 18
            glass.contentView = navigation
            navigation.cell?.isBordered = false
            navigationContainer = glass
        } else {
            navigationContainer = navigation
        }
        super.init()
        edge.boxType = .separator
        navigation.segmentCount = 2
        navigation.trackingMode = .momentary
        navigation.controlSize = .large
        navigation.segmentDistribution = .fillEqually
        navigation.setAccessibilityLabel("Settings history")
        navigation.setImage(
            NSImage(systemSymbolName: "chevron.backward", accessibilityDescription: "Back"), forSegment: 0)
        navigation.setImage(
            NSImage(systemSymbolName: "chevron.forward", accessibilityDescription: "Forward"), forSegment: 1)
        navigation.setToolTip("Back  ⌘[", forSegment: 0)
        navigation.setToolTip("Forward  ⌘]", forSegment: 1)
        navigation.target = self
        navigation.action = #selector(navigateHistory(_:))

        sidebar.hasVerticalScroller = false
        sidebar.onSelect = { [weak self] section, _ in self?.select(section) }
        material.content.addSubview(sidebar)
        add(material, background, edge, heading, navigationContainer, scroll)
        document.add(general, accounts, shortcuts)
        general.manage = { [weak self] in self?.select(.accounts) }
        displaySection()
    }
    required init?(coder: NSCoder) { nil }

    private func refreshSidebar() {
        let items = SettingsSection.allCases.map { page in
            let symbol =
                switch page {
                case .general: "gearshape"
                case .accounts: "person.crop.circle"
                case .shortcuts: "keyboard"
                }
            return NavigationItem(page, page.rawValue, symbol: symbol, height: 32)
        }
        sidebar.animationsEnabled = preferences.panelAnimations
        sidebar.apply(items, selected: section)
    }

    @objc private func navigateHistory(_ sender: NSSegmentedControl) {
        guard sender.selectedSegment >= 0 else { return }
        navigate(sender.selectedSegment == 0 ? -1 : 1)
    }

    func select(_ destination: SettingsSection) {
        guard destination != section else {
            if section == .accounts { accounts.refresh(opening: true) }
            refresh()
            return
        }
        history.removeSubrange((position + 1)..<history.endIndex)
        history.append(destination)
        position += 1
        displaySection()
    }

    func navigate(_ delta: Int) {
        guard history.indices.contains(position + delta) else { return }
        position += delta
        displaySection()
    }

    private func displaySection() {
        section = history[position]
        heading.stringValue = section.rawValue
        refreshSidebar()
        navigation.setEnabled(position > 0, forSegment: 0)
        navigation.setEnabled(position < history.count - 1, forSegment: 1)
        general.isHidden = section != .general
        accounts.isHidden = section != .accounts
        shortcuts.isHidden = section != .shortcuts
        if section == .accounts { accounts.refresh(opening: true) }
        general.refresh()
        needsLayout = true
        layoutSubtreeIfNeeded()
        scroll.contentView.scroll(to: .zero)
        if let responder = window?.firstResponder as? NSView, responder.isHiddenOrHasHiddenAncestor {
            window?.makeFirstResponder(sidebar)
        }
    }

    func refresh() {
        sidebar.animationsEnabled = preferences.panelAnimations
        general.refresh()
        if section == .accounts { accounts.refresh(opening: false) }
    }

    fileprivate func handleShortcut(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .control, .option, .shift])
        guard let index = SettingsSection.allCases.firstIndex(of: section) else { return false }
        if flags == .command {
            switch event.charactersIgnoringModifiers {
            case "[": navigate(-1)
            case "]": navigate(1)
            case "1": select(.general)
            case "2": select(.accounts)
            case "3": select(.shortcuts)
            default: return false
            }
            return true
        }
        if event.keyCode == 48, flags == .control || flags == [.control, .shift] {
            let sections = SettingsSection.allCases
            let delta = flags.contains(.shift) ? -1 : 1
            select(sections[(index + delta + sections.count) % sections.count])
            return true
        }
        return false
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        let left: CGFloat = 188
        material.place(0, 0, left, h)
        edge.place(left, 0, 1, h)
        background.place(left + 1, 0, w - left - 1, h)
        sidebar.place(0, 58, left, h - 58)
        navigationContainer.place(left + 9, 8, 74, 36)
        heading.place(left + 93, 16, w - left - 120, 24)
        scroll.place(left + 1, 52, w - left - 1, h - 52)
        let size = scroll.contentSize
        let pageHeight: CGFloat
        switch section {
        case .general: pageHeight = 382
        case .accounts: pageHeight = 420
        case .shortcuts: pageHeight = shortcuts.requiredHeight
        }
        document.place(0, 0, size.width, max(size.height, pageHeight))
        for page in [general, accounts, shortcuts] { page.frame = document.bounds }
    }
}

/// Owns the single reusable window. Its contents can also be mounted directly
/// in the playground, with a separate in-memory preferences instance.
@MainActor final class SettingsPresenter {
    let content: SettingsContent
    private(set) var window: NSWindow?

    init(model: ConversationModel, preferences: WindowPreferences) {
        content = SettingsContent(model: model, preferences: preferences)
    }
    func open(_ section: SettingsSection?, from parent: NSWindow?) {
        if window == nil {
            window = makeSettingsWindow(content: content)
            window?.center()
        }
        if let section { content.select(section) }
        content.refresh()
        guard parent?.isVisible == true else { return }
        window?.makeKeyAndOrderFront(nil)
    }
    func close() { window?.close() }
}
