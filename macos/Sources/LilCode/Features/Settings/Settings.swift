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
    window.configureToolbar(
        "LilCode.Settings", title: content.toolbarTitle, backdrops: [content.backdrop],
        navigation: (content.historyView, .fixed(SettingsContent.sidebarWidth)))
    window.isReleasedWhenClosed = false
    window.tabbingMode = .disallowed
    window.minSize = NSSize(width: 700, height: 484)
    window.contentView = content
    window.toolbarControls = [content.historyView]
    window.initialFirstResponder = content.sidebar
    window.autorecalculatesKeyViewLoop = true
    window.layoutIfNeeded()
    content.needsLayout = true
    content.layoutSubtreeIfNeeded()
    return window
}

final class SettingsContent: Surface {
    fileprivate static let sidebarWidth: CGFloat = 188
    private let material = MaterialPane()
    private let background = Surface(.windowBackgroundColor)
    private let edge = WindowSeparator(.vertical)
    let backdrop = ToolbarBackdrop()
    private let heading = label("", 15, .labelColor, .semibold)
    let toolbarTitle = ToolbarTitle()
    private let navigationContainer = ToolbarHistoryButtons("Settings history")
    fileprivate let historyView: NSView
    let sidebar = NavigationList<SettingsSection>("Settings sections")
    private let preferences: WindowPreferences
    private let general: SettingsGeneral
    private let accounts: AccountsView
    private let shortcuts = SettingsShortcuts()
    private let document = Surface()
    private lazy var scroll = scrollView(document)
    private var history = NavigationHistory(SettingsSection.general)
    private(set) var section: SettingsSection = .general
    override var mouseDownCanMoveWindow: Bool { false }

    init(model: ConversationModel, preferences: WindowPreferences) {
        historyView = navigationContainer.glassView()
        self.preferences = preferences
        general = SettingsGeneral(model: model, preferences: preferences)
        accounts = AccountsView(model: model)
        super.init()
        navigationContainer.navigate = { [weak self] in self?.navigate($0) }

        sidebar.hasVerticalScroller = false
        sidebar.onSelect = { [weak self] section, _ in self?.select(section) }
        material.content.addSubview(sidebar)
        toolbarTitle.addSubview(heading)
        toolbarTitle.arrange = { [heading] frame in heading.frame = frame }
        add(material, background, edge, scroll, backdrop, toolbarTitle, historyView)
        backdrop.track(scroll)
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

    func select(_ destination: SettingsSection) {
        guard destination != section else {
            if section == .accounts { accounts.refresh(opening: true) }
            refresh()
            return
        }
        history.visit(destination)
        displaySection()
    }

    func navigate(_ delta: Int) {
        guard history.move(delta) != nil else { return }
        displaySection()
    }

    private func displaySection() {
        section = history.current
        heading.stringValue = section.rawValue
        refreshSidebar()
        history.update(navigationContainer)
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

    private static let shortcutKeys = Shortcut.commands(in: .settings).flatMap { action in
        action.definition.keys.map { (key: $0, action: action) }
    }

    fileprivate func handleShortcut(_ event: NSEvent) -> Bool {
        guard let action = Self.shortcutKeys.first(where: { $0.key.matches(event) })?.action else { return false }
        switch action {
        case .back: navigate(-1)
        case .forward: navigate(1)
        case .general: select(.general)
        case .accounts: select(.accounts)
        case .shortcuts: select(.shortcuts)
        case .nextSection, .previousSection:
            let sections = SettingsSection.allCases
            guard let index = sections.firstIndex(of: section) else { return false }
            let delta = action == .previousSection ? -1 : 1
            select(sections[(index + delta + sections.count) % sections.count])
        default: return false
        }
        return true
    }

    override func layout() {
        super.layout()
        let w = bounds.width
        let h = bounds.height
        let left = Self.sidebarWidth
        material.place(0, 0, left, h)
        let bar = ToolbarLayout(in: window)
        edge.place(left - 1, 0, 1, h)
        background.place(left, 0, w - left, h)
        material.layoutSidebar(sidebar, below: bar.height + 6)
        if historyView.superview === self {
            bar.position(historyView, x: left + 8, width: ToolbarHistoryButtons.width)
        }
        let titleX = historyView.convert(historyView.bounds, to: self).maxX + 10
        let titleHeight = heading.fittingSize.height
        toolbarTitle.position(
            NSRect(x: titleX, y: bar.midY - titleHeight / 2, width: max(0, w - titleX - 20), height: titleHeight),
            in: self)
        backdrop.place(left, 0, w - left, bar.height)
        scroll.place(left, 0, w - left, h)
        if scroll.scrollerInsets.top != bar.height { scroll.scrollerInsets.top = bar.height }
        let size = scroll.contentSize
        let pageHeight: CGFloat
        switch section {
        case .general: pageHeight = general.requiredHeight(width: size.width)
        case .accounts: pageHeight = 420
        case .shortcuts: pageHeight = shortcuts.requiredHeight(width: size.width)
        }
        document.place(0, 0, size.width, max(size.height, bar.height + pageHeight))
        for page in [general, accounts, shortcuts] {
            page.place(0, bar.height, size.width, document.bounds.height - bar.height)
        }
    }
}

/// Owns the single reusable window. Its contents can also be mounted directly
/// in Pixelbook, with a separate in-memory preferences instance.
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
