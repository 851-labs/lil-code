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
public final class ComboBox: NSButton, NSPopoverDelegate {
    public var onSelect: (String) -> Void = { _ in }
    public private(set) var selectedID: String?
    public private(set) var options = [ComboOption]()
    private let label: String
    private let placeholder: String
    private var popover: NSPopover?
    private weak var original: NSResponder?
    private var contents: ComboPanel?

    /// Build the native views only for pickers that have actually been opened.
    public var panel: ComboPanel {
        if let contents { return contents }
        let panel = ComboPanel(placeholder: placeholder)
        panel.update(options, selected: selectedID)
        panel.onSelect = { [weak self] id in self?.choose(id) }
        panel.onDismiss = { [weak self] in self?.dismiss() }
        contents = panel
        return panel
    }

    public init(_ label: String, placeholder: String) {
        self.label = label
        self.placeholder = placeholder
        super.init(frame: .zero)
        title = label
        bezelStyle = .accessoryBar
        showsBorderOnlyWhileMouseInside = true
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
        contents?.update(options, selected: selectedID)
    }

    public func choose(_ id: String) {
        guard isEnabled, options.contains(where: { $0.id == id }) else { return }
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
        if popover != nil {
            dismiss()
            return
        }
        guard isEnabled, let window, window.isVisible, !visibleRect.isEmpty else { return }
        original = focusOwner(in: window)
        let panel = panel
        panel.reset()
        let size = panel.sizeFitting(window.contentView?.bounds.size ?? window.frame.size)
        panel.setFrameSize(size)
        let controller = NSViewController()
        controller.view = panel
        let popover = NSPopover()
        popover.contentViewController = controller
        popover.contentSize = size
        popover.behavior = .transient
        popover.animates = !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        popover.delegate = self
        self.popover = popover
        popover.show(relativeTo: bounds, of: self, preferredEdge: isFlipped ? .maxY : .minY)
        if popover.isShown {
            setAccessibilityExpanded(true)
            panel.focusSearch()
        } else {
            self.popover = nil
            original = nil
        }
    }

    private func focusOwner(in window: NSWindow) -> NSResponder? {
        if let editor = window.firstResponder as? NSTextView, editor.isFieldEditor {
            return editor.delegate as? NSControl
        }
        return window.firstResponder
    }

    public func dismiss() {
        guard let popover else { return }
        let responder = original
        popover.close()
        // Outside clicks close the transient popover through AppKit. Restore
        // focus only on an explicit dismissal, leaving clicked controls alone.
        if let window, let responder, focusOwner(in: window) !== responder {
            window.makeFirstResponder(responder)
        }
    }

    public func popoverWillClose(_ notification: Notification) {
        popover = nil
        original = nil
        setAccessibilityExpanded(false)
    }

    public override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil { popover?.close() }
        super.viewWillMove(toWindow: newWindow)
    }
}
