import AppKit

public final class ToolbarPanelButton: NSButton {
    public var invoke: () -> Void = {}
    public init(_ symbol: String, _ help: String) {
        super.init(frame: NSRect(x: 0, y: 0, width: 36, height: 36))
        title = ""
        toolTip = help
        setAccessibilityLabel(help)
        imagePosition = .imageOnly
        image = NSImage(systemSymbolName: symbol, accessibilityDescription: help)
        symbolConfiguration = .init(pointSize: NSFont.systemFontSize, weight: .medium, scale: .large)
        if #available(macOS 26, *) {
            controlSize = .large
            bezelStyle = .glass
            borderShape = .circle
        } else {
            bezelStyle = .circular
        }
        isBordered = true
        target = self
        action = #selector(pressed)
    }
    public required init?(coder: NSCoder) { nil }
    @objc private func pressed() { invoke() }
}
