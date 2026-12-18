import AppKit
import LilCodeUI

/// Search and compose share one toolbar surface. History stays in Go and
/// the command palette, independent of the visibility of the sidebar.
final class SidebarActions: NSSegmentedControl {
    static let width: CGFloat = 66

    var search: () -> Void = {}
    var compose: () -> Void = {}

    init() {
        super.init(frame: NSRect(x: 0, y: 0, width: Self.width, height: 36))
        setAccessibilityLabel("Thread actions")
        segmentCount = 2
        trackingMode = .momentary
        segmentDistribution = .fillEqually
        var symbol = NSImage.SymbolConfiguration(pointSize: NSFont.systemFontSize, weight: .medium, scale: .large)
        if #available(macOS 26, *) {
            controlSize = .extraLarge
            // Borderless segments tint template images gray, even in an active toolbar.
            symbol = symbol.applying(.init(paletteColors: [.textColor]))
        } else {
            controlSize = .large
        }
        let items = [
            ("magnifyingglass", Shortcut.palette.help("Open command palette")),
            ("square.and.pencil", Shortcut.newThread.help("New thread")),
        ]
        for (index, item) in items.enumerated() {
            let image = NSImage(systemSymbolName: item.0, accessibilityDescription: item.1)
            // Image-only segments otherwise keep AppKit's 40-point toolbar minimum
            // even when the group is narrower, shifting the second hit target.
            setWidth(Self.width / CGFloat(segmentCount), forSegment: index)
            setImage(image?.withSymbolConfiguration(symbol), forSegment: index)
            setToolTip(item.1, forSegment: index)
        }
        target = self
        action = #selector(activate)
    }
    required init?(coder: NSCoder) { nil }

    @objc private func activate() {
        guard isEnabled else { return }
        switch selectedSegment {
        case 0: search()
        case 1: compose()
        default: break
        }
    }
}
