import AppKit

/// Plain selectable text preserves the complete request. No action is executed
/// by opening the sheet, dismissing it or pressing Return on the default button.
@MainActor func confirmApproval(
    in window: NSWindow, details: String, allow: Bool, completion: @escaping @MainActor (Bool) -> Void
) {
    let alert = NSAlert()
    alert.messageText = allow ? "Allow this action once?" : "Decline this action?"
    alert.informativeText = "Review the exact request and its project before confirming."
    alert.addButton(withTitle: "Cancel")
    alert.addButton(withTitle: allow ? "Allow Once" : "Decline")
    let area = NSScrollView(frame: NSRect(x: 0, y: 0, width: 480, height: 280))
    area.hasVerticalScroller = true
    area.borderType = .bezelBorder
    let text = NSTextView(frame: area.contentView.bounds)
    text.isEditable = false
    text.isRichText = false
    text.isSelectable = true
    text.isHorizontallyResizable = false
    text.autoresizingMask = .width
    text.textContainer?.widthTracksTextView = true
    text.textContainerInset = NSSize(width: 6, height: 8)
    text.font = .monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
    text.string = details
    text.setAccessibilityLabel("Full approval request")
    area.documentView = text
    alert.accessoryView = area
    alert.beginSheetModal(for: window) { reply in completion(reply == .alertSecondButtonReturn) }
}
