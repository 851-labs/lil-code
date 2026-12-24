import AppKit
import LilCodeUI

private final class PreviewPanel: NSPanel {
    override func cancelOperation(_ sender: Any?) { sheetParent?.endSheet(self) }
}

/// The sheet receives the supplied contents directly. No asset name is
/// interpreted as an executable command, a URL or a path on this Mac.
@MainActor
enum TranscriptPreview {
    static func image(_ image: NSImage, name: String, from sender: NSView) {
        let picture = NSImageView()
        picture.image = image
        picture.imageScaling = .scaleProportionallyUpOrDown
        picture.setAccessibilityLabel(name)
        present(name, content: picture, from: sender)
    }

    static func file(_ path: String, source: String, from sender: NSView) {
        let reading = Reading()
        let language = (path as NSString).pathExtension
        reading.display(Typeset.code(source, language: language))
        reading.isVerticallyResizable = true
        reading.autoresizingMask = [.width]
        let scroll = scrollView(reading)
        present((path as NSString).lastPathComponent, content: scroll, from: sender)
        reading.place(
            0, 0, scroll.contentSize.width,
            max(scroll.contentSize.height, reading.measure(width: scroll.contentSize.width)))
    }

    private static func present(_ name: String, content: NSView, from sender: NSView) {
        guard let window = sender.window, window.attachedSheet == nil else { return }
        let width = min(760, max(260, window.frame.width - 64))
        let height = min(540, max(220, window.frame.height - 110))
        let panel = PreviewPanel(
            contentRect: NSRect(x: 0, y: 0, width: width, height: height),
            styleMask: [.titled], backing: .buffered, defer: false)
        panel.title = name
        let root = Surface(.windowBackgroundColor)
        let heading = label(name, 14, .labelColor, .semibold)
        let close = ActionButton("", "Done", role: .primary)
        close.invoke = { [weak panel] in panel?.cancelOperation(nil) }
        close.keyEquivalent = "\u{1b}"
        close.place(width - 90, 12, 76, 28)
        heading.place(20, 17, width - 120, 20)
        content.place(20, 54, width - 40, height - 74)
        root.add(heading, close, content)
        panel.contentView = root
        window.beginSheet(panel) { [weak sender, weak window] _ in
            guard let window, let sender, sender.window === window else { return }
            window.makeFirstResponder(sender)
        }
    }
}
