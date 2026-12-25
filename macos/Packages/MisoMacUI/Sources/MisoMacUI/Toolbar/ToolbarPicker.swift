import AppKit

/// A single selection in a unified toolbar. The pop-up button owns the
/// checkmark, keyboard handling, and the selected item's position in the menu.
public final class ToolbarPicker: NSPopUpButton {
    public var onChange: (Int) -> Void = { _ in }

    public init(_ labels: [String], selected: Int, name: String) {
        precondition(labels.indices.contains(selected))
        super.init(frame: .zero, pullsDown: false)
        addItems(withTitles: labels)
        selectItem(at: selected)
        setAccessibilityLabel(name)
        target = self
        action = #selector(pick)
    }
    public required init?(coder: NSCoder) { nil }

    @objc private func pick() {
        guard indexOfSelectedItem >= 0 else { return }
        onChange(indexOfSelectedItem)
    }

    public func toolbarItem(identifier: NSToolbarItem.Identifier) -> NSToolbarItem {
        let item = NSToolbarItem(itemIdentifier: identifier)
        item.label = accessibilityLabel() ?? ""
        item.autovalidates = false
        item.view = self
        item.isBordered = true
        return item
    }
}
