import AppKit

/// Closure-based target/action convenience. AppKit owns drawing, interaction,
/// keyboard focus, accessibility and control metrics.
open class ActionButton: NSButton {
    /// Emphasis never assigns a default key. Approval must be deliberate.
    public enum Role { case standard, primary, destructive }
    /// Ghost buttons keep their hit area and reveal a bezel on hover or press.
    public enum Style { case standard, ghost }

    public var role: Role {
        didSet { if role != oldValue { updateRole() } }
    }
    public var invoke: () -> Void = {}
    public var icon: String { didSet { if oldValue != icon { updateImage() } } }
    public var iconSize: CGFloat = 13 {
        didSet { symbolConfiguration = .init(pointSize: iconSize, weight: .regular) }
    }
    public var fitted: CGFloat { ceil(fittingSize.width) }

    public init(
        _ icon: String = "", _ text: String = "", tip: String? = nil, role: Role = .standard,
        style: Style = .standard, size: NSControl.ControlSize = .regular
    ) {
        self.icon = icon
        self.role = role
        super.init(frame: .zero)
        title = text
        controlSize = size
        if style == .ghost {
            bezelStyle = .accessoryBar
            showsBorderOnlyWhileMouseInside = true
        }
        if #available(macOS 26, *) { borderShape = .capsule }
        toolTip = tip ?? (text.isEmpty ? nil : text)
        target = self
        action = #selector(pressed)
        updateRole()
        updateImage()
        setAccessibilityLabel(tip ?? text)
    }
    public required init?(coder: NSCoder) { nil }

    /// A symbol-only action with a circular bezel and a spoken name.
    public static func circular(_ icon: String, tip: String, style: Style = .standard) -> ActionButton {
        let button = ActionButton(icon, tip: tip, style: style, size: .large)
        if #available(macOS 26, *) {
            button.borderShape = .circle
        } else if style == .standard {
            button.bezelStyle = .circular
        }
        return button
    }

    public static func checkbox(_ title: String) -> NSButton {
        NSButton(checkboxWithTitle: title, target: nil, action: nil)
    }

    @objc private func pressed() { if isEnabled { invoke() } }

    private func updateRole() {
        hasDestructiveAction = role == .destructive
        switch role {
        case .standard: bezelColor = nil
        case .primary: bezelColor = .controlAccentColor
        case .destructive: bezelColor = .systemRed
        }
    }

    private func updateImage() {
        image = icon.isEmpty ? nil : NSImage(systemSymbolName: icon, accessibilityDescription: nil)
        imagePosition = image == nil ? .noImage : title.isEmpty ? .imageOnly : .imageLeading
    }

    public func caption(_ name: String, accessibility: String? = nil) {
        if toolTip == title || toolTip == nil { toolTip = accessibility ?? name }
        if title != name {
            title = name
            updateImage()
        }
        setAccessibilityLabel(accessibility ?? name)
    }

    public func choose(_ values: [String], current: String, select: @escaping (String) -> Void) {
        let menu = NSMenu()
        for value in values {
            let item = NSMenuItem(title: value, action: #selector(pick(_:)), keyEquivalent: "")
            item.target = self
            item.state = value == current ? .on : .off
            menu.addItem(item)
        }
        choice = select
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: isFlipped ? bounds.maxY + 4 : -4), in: self)
        choice = nil
    }
    private var choice: ((String) -> Void)?
    @objc private func pick(_ sender: NSMenuItem) { choice?(sender.title) }
}
