import AppKit
import LilCodeClient
import LilCodeUI

/// The secure field is the only editor for a portable key. Nothing is bound
/// to the setup model, window restoration, defaults or a draft.
@MainActor final class CodexAccountSheet: NSObject, NSTextFieldDelegate {
    let window: NSPanel
    let key = NSSecureTextField()
    let billing = NSButton(
        checkboxWithTitle: "I understand that API use is billed separately from ChatGPT.",
        target: nil, action: nil)
    let sharing = NSButton(
        checkboxWithTitle: "Share this key with all current and future fully paired devices.",
        target: nil, action: nil)
    let save = Tool("", "Save Account")
    let dismiss = Tool("", "Cancel")
    private let validation = label("", 12, .secondaryLabelColor)
    private var reply: (@MainActor (Data?) -> Void)?

    init(name: String, reply: @escaping @MainActor (Data?) -> Void) {
        self.reply = reply
        window = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 482, height: 323),
            styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        super.init()
        window.title = "Add Codex API Account"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.hidesOnDeactivate = false
        window.autorecalculatesKeyViewLoop = true
        let content = Surface(.windowBackgroundColor)
        window.contentView = content
        let title = label(window.title, 18, .labelColor, .semibold)
        let detail = NSTextField(
            wrappingLabelWithString:
                "Save \(name) on this Mac’s \(AppEdition.current.name) server. Saving the key won’t contact OpenAI, verify the key or start a task."
        )
        detail.textColor = .secondaryLabelColor
        let caption = label("OpenAI API key", 13, .labelColor, .medium)
        key.placeholderString = "Enter your API key"
        key.setAccessibilityLabel("OpenAI API key")
        key.controlSize = .large
        key.delegate = self
        (key.cell as? NSSecureTextFieldCell)?.echosBullets = true
        for button in [billing, sharing] {
            button.target = self
            button.action = #selector(check)
        }
        save.invoke = { [weak self] in self?.commit() }
        dismiss.invoke = { [weak self] in self?.cancel() }
        dismiss.keyEquivalent = "\u{1b}"
        content.add(title, detail, caption, key, validation, billing, sharing, dismiss, save)
        title.place(24, 18, 434, 24)
        detail.place(24, 49, 434, 38)
        caption.place(24, 98, 434, 18)
        key.place(24, 121, 434, 30)
        validation.place(24, 154, 434, 18)
        billing.place(22, 182, 440, 20)
        sharing.place(22, 210, 440, 20)
        let note = label("Only pair devices you trust. Each device receives the key.", 12, .secondaryLabelColor)
        content.add(note)
        note.place(43, 233, 415, 18)
        dismiss.place(232, 269, 102, 32)
        save.place(338, 269, 126, 32)
        window.initialFirstResponder = key
        check()
    }

    func controlTextDidBeginEditing(_ obj: Notification) {
        (key.currentEditor() as? NSTextView)?.allowsUndo = false
    }

    func controlTextDidChange(_ obj: Notification) { check() }

    @objc private func check() {
        validation.stringValue = ""
        save.isEnabled = reply != nil && billing.state == .on && sharing.state == .on && !key.stringValue.isEmpty
    }

    private func commit() {
        guard reply != nil, billing.state == .on, sharing.state == .on else { return }
        let bytes = Data(key.stringValue.utf8)
        guard (1...4096).contains(bytes.count), bytes.allSatisfy({ (33...126).contains($0) }) else {
            validation.stringValue = "Enter a single key without spaces or line breaks."
            window.makeFirstResponder(key)
            if window.isVisible {
                NSAccessibility.post(
                    element: window, notification: .announcementRequested,
                    userInfo: [
                        .announcement: validation.stringValue,
                        .priority: NSAccessibilityPriorityLevel.high.rawValue,
                    ])
            }
            return
        }
        finish(bytes)
    }

    func cancel() { finish(nil) }

    private func finish(_ bytes: Data?) {
        guard let reply else { return }
        self.reply = nil
        save.isEnabled = false
        key.currentEditor()?.string = ""
        key.abortEditing()
        key.stringValue = ""
        if let parent = window.sheetParent {
            parent.endSheet(window, returnCode: bytes == nil ? .cancel : .OK)
        }
        window.orderOut(nil)
        reply(bytes)
    }
}
