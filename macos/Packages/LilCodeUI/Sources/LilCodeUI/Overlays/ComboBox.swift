import AppKit

public struct ComboOption: Equatable {
    public let id: String
    public let title: String
    public let symbol: String
    public let detail: String
    public let section: String
    public let keywords: String

    public init(
        _ id: String, _ title: String, symbol: String = "", detail: String = "", section: String = "",
        keywords: String = ""
    ) {
        self.id = id
        self.title = title
        self.symbol = symbol
        self.detail = detail
        self.section = section
        self.keywords = keywords
    }
}

/// A compact button for a searchable list of values. The owner supplies the
/// checked value, so an action such as “Manage Accounts…” can share the list.
public final class ComboBox: ActionButton {
    /// Switch the contents of the open menu while retaining its search
    /// field, keyboard focus, accessibility relationship and glass surface.
    public struct Submenu {
        let title: String
        let help: String
        let options: [ComboOption]
        let select: (String) -> Void

        public init(title: String, help: String, options: [ComboOption], select: @escaping (String) -> Void) {
            self.title = title
            self.help = help
            self.options = options
            self.select = select
        }
    }

    public var submenu: (String) -> Submenu? = { _ in nil }
    private var submenuID: String?

    public var placement: Popper.Placement {
        didSet { popper?.placement = placement }
    }
    public var onSelect: (String) -> Void = { _ in }
    public private(set) var selectedID: String?
    public private(set) var options = [ComboOption]()
    private let label: String
    private let placeholder: String
    private let maximumMenuWidth: CGFloat
    private let keepsMenuInWindow: Bool
    private var popper: Popper?
    private var contents: ComboPanel?

    /// Build the native views only for pickers that have actually been opened.
    public var panel: ComboPanel {
        if let contents { return contents }
        let panel = ComboPanel(placeholder: placeholder, maximumWidth: maximumMenuWidth)
        panel.update(options, selected: selectedID)
        panel.onSelect = { [weak self] in self?.choose($0) }
        panel.onDismiss = { [weak self] in self?.dismiss() }
        contents = panel
        return panel
    }

    public init(
        _ label: String, placeholder: String, placement: Popper.Placement = .init(),
        maximumMenuWidth: CGFloat = 300, keepsMenuInWindow: Bool = false
    ) {
        self.keepsMenuInWindow = keepsMenuInWindow
        self.placement = placement
        self.maximumMenuWidth = maximumMenuWidth
        self.label = label
        self.placeholder = placeholder
        super.init("", label, style: .ghost)
        toolTip = nil
        imageHugsTitle = true
        imageScaling = .scaleProportionallyDown
        lineBreakMode = .byTruncatingTail
        setAccessibilityRole(.popUpButton)
        setAccessibilityLabel(label)
        setAccessibilityExpanded(false)
        target = self
        action = #selector(toggle)
    }
    public required init?(coder: NSCoder) { nil }

    public override var image: NSImage? {
        didSet { imagePosition = image == nil ? .noImage : .imageLeading }
    }

    /// IDs must be unique within the list. Callers may shorten the button
    /// title or override its image afterward without changing the options.
    public func update(_ options: [ComboOption], selected: String?) {
        let value = options.first { $0.id == selected }
        self.options = options
        selectedID = value?.id
        title = value?.title ?? label
        image = value.flatMap { $0.symbol.isEmpty ? nil : symbolImage(named: $0.symbol) }
        setAccessibilityValue(value?.title)
        // A dismissed picker can still be fading out or parked in the window.
        // Leave that image alone. show(_:) opens on the current options and
        // selection before restoring focus, even after a rapid second click.
        if popper == nil, contents?.superview is Popper { return }
        if let submenuID {
            guard options.contains(where: { $0.id == submenuID }), let page = submenu(submenuID) else {
                dismiss()
                return
            }
            contents?.update(page.options, selected: nil)
        } else {
            contents?.update(options, selected: selectedID)
        }
        popper?.reposition()
    }

    public func choose(_ id: String) {
        guard isEnabled, options.contains(where: { $0.id == id }) else { return }
        if let page = submenu(id) {
            guard window != nil else { return }
            submenuID = id
            show(page)
            return
        }
        dismiss()
        onSelect(id)
    }

    public override func keyDown(with event: NSEvent) {
        if [36, 76, 125, 126].contains(event.keyCode),
            event.modifierFlags.intersection([.control, .command]).isEmpty
        {
            toggle()
        } else {
            super.keyDown(with: event)
        }
    }

    @objc private func toggle() {
        if popper != nil {
            dismiss()
            return
        }
        guard isEnabled, window != nil else { return }
        show(nil)
    }

    private func show(_ page: Submenu?) {
        let panel = panel
        panel.setAccessibilityLabel(page?.title)
        panel.setAccessibilityHelp(page?.help)
        panel.open(page?.options ?? options, selected: page == nil ? selectedID : nil)
        // The parent and child can both have rows with the same ID. A
        // callback from a closing menu must never pick a different project.
        panel.onSelect = { [weak self, parent = submenuID] id in
            guard let self, popper?.isPresented == true, submenuID == parent else { return }
            if let parent {
                guard let page = submenu(parent), page.options.contains(where: { $0.id == id }) else { return }
                page.select(id)
            } else {
                choose(id)
            }
        }
        if let popper {
            popper.reposition()
            panel.focusSearch()
            return
        }
        let menu =
            (panel.superview as? Popper)
            ?? Popper(content: panel, placement: placement, sizeThatFits: panel.sizeFitting)
        menu.keepsHierarchy = keepsMenuInWindow
        menu.placement = placement
        let shadow = NSShadow()
        shadow.shadowOffset = CGSize(width: 0, height: -4)
        shadow.shadowBlurRadius = 12
        shadow.shadowColor = NSColor.black.withAlphaComponent(0.15)
        menu.shadow = shadow
        menu.onDismiss = { [weak self] in
            self?.popper = nil
            self?.submenuID = nil
            self?.setAccessibilityExpanded(false)
            self?.setAccessibilityLinkedUIElements([])
        }
        guard menu.present(relativeTo: self) else {
            submenuID = nil
            return
        }
        popper = menu
        setAccessibilityExpanded(true)
        setAccessibilityLinkedUIElements([panel])
        panel.focusSearch()
    }

    public func dismiss() { popper?.dismiss() }

    public override var isEnabled: Bool {
        didSet { if !isEnabled { dismiss() } }
    }

    public override func viewDidHide() {
        super.viewDidHide()
        dismiss()
    }

    public override func viewWillMove(toWindow newWindow: NSWindow?) {
        if window !== newWindow {
            popper?.dismiss(animated: false)
            if let menu = contents?.superview as? Popper { menu.removeFromSuperview() }
        }
        super.viewWillMove(toWindow: newWindow)
    }
}
