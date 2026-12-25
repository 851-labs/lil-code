import AppKit
import MisoMacUI

/// A provider grants access to individual previews. Markdown alone cannot
/// cause a network request or a read from the local file system.
@MainActor
package struct TranscriptAssets {
    private(set) var revision = UUID()
    package var images: [String: () -> NSImage?] = [:] { didSet { revision = UUID() } }
    package var files: [String: String] = [:] { didSet { revision = UUID() } }

    package var openWeb: (URL) -> Void = { NSWorkspace.shared.open($0) }

    package init(images: [String: () -> NSImage?] = [:], files: [String: String] = [:]) {
        self.images = images
        self.files = files
    }

    enum Destination: Equatable {
        case web(URL)
        case image(String)
        case file(String)
    }

    func destination(_ value: String) -> Destination? {
        if value.hasPrefix("document:") {
            let key = String(value.dropFirst(9))
            return files[key] == nil ? nil : .file(key)
        }
        if value.hasPrefix("asset:") {
            let key = String(value.dropFirst(6))
            return images[key] == nil ? nil : .image(key)
        }
        guard let url = URL(string: value, encodingInvalidCharacters: false),
            let scheme = url.scheme?.lowercased(), ["http", "https"].contains(scheme),
            let host = url.host, !host.isEmpty, url.user == nil, url.password == nil
        else { return nil }
        return .web(url)
    }

    /// Resolve again on activation in case a provider withdrew an attachment.
    package func open(_ link: String, from sender: Reading) {
        switch destination(link) {
        case .web(let url): openWeb(url)
        case .file(let key):
            guard let source = files[key] else { return }
            TranscriptPreview.file(key, source: source, from: sender)
        case .image(let key):
            guard let image = images[key]?() else { return }
            TranscriptPreview.image(image, name: key, from: sender)
        case nil: break
        }
    }
}

package final class TranscriptButton: ActionButton {

    private let circular: Bool

    init(_ symbol: String, _ name: String, circular: Bool = false) {
        self.circular = circular
        super.init()
        isBordered = false
        imagePosition = .imageOnly
        contentTintColor = circular ? .labelColor : .secondaryLabelColor
        if circular { symbolConfiguration = .init(pointSize: 17, weight: .regular) }
        setIcon(symbol, name)
    }
    required init?(coder: NSCoder) { nil }

    package override func draw(_ dirtyRect: NSRect) {
        if circular {
            let ring = NSBezierPath(ovalIn: bounds.insetBy(dx: 0.5, dy: 0.5))
            NSColor.textBackgroundColor.setFill()
            ring.fill()
            NSColor.separatorColor.setStroke()
            ring.stroke()
        }
        super.draw(dirtyRect)
    }

    func setIcon(_ symbol: String, _ name: String) {
        icon = symbol
        toolTip = name
        setAccessibilityLabel(name)
    }

    package override func keyDown(with event: NSEvent) {
        if event.keyCode == 36 || event.keyCode == 76 { performClick(nil) } else { super.keyDown(with: event) }
    }

    func copyText(_ text: String, name: String, to board: NSPasteboard = .general) {
        board.clearContents()
        guard board.setString(text, forType: .string) else { return }
        setIcon("checkmark", "Copied")
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            self?.setIcon("doc.on.doc", name)
        }
    }
}
