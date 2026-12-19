import AppKit
import LilCodeUI
import MarkdownBlocks

/// Keep contiguous prose in a single selectable TextKit view. Only a fence
/// interrupts selection. Appending to a reply reuses its existing views.
final class MarkdownReply: Surface {
    private var original: String?
    private var imageKeys: Set<String> = []
    private var pending: Task<Void, Never>?
    private var measured: (width: CGFloat, height: CGFloat)?
    private(set) var pieces = [NSView]()
    private var wrapped = Set<Int>()
    var open: (String, Reading) -> Void = { _, _ in }
    var wrap: (Int) -> Void = { _ in }
    var resized: () -> Void = {}

    deinit { pending?.cancel() }

    func show(_ source: String, assets: TranscriptAssets, wraps: Set<Int>) {
        if wraps != wrapped {
            wrapped = wraps
            measured = nil
            for (i, view) in pieces.enumerated() {
                (view as? BlockRow)?.setWrapped(wrapped.contains(i))
            }
        }
        let keys = Set(assets.images.keys)
        if let original, keys == imageKeys, source.utf8.elementsEqual(original.utf8) { return }
        original = source
        imageKeys = keys
        pending?.cancel()
        pending = nil
        if source.utf8.count <= 16_384 {
            update(MarkdownParser.parse(source), assets: assets)
            return
        }
        // A late parse may not replace a newer delta or retain an unmounted row.
        pending = Task { [weak self] in
            guard !Task.isCancelled else { return }
            let document = await Task.detached(priority: .userInitiated) { MarkdownParser.parse(source) }.value
            guard let self, !Task.isCancelled else { return }
            update(document, assets: assets)
            resized()
        }
    }

    private func update(_ document: MarkdownDocument, assets: TranscriptAssets) {
        let parts = MarkdownText(document: document, assets: assets).parts()
        measured = nil
        while pieces.count > parts.count { pieces.removeLast().removeFromSuperview() }
        for (i, part) in parts.enumerated() {
            let old = i < pieces.count ? pieces[i] : nil
            let view: NSView
            switch part {
            case .prose(let text):
                let reading = old as? Reading ?? Reading()
                reading.hasChips = true
                reading.onLink = { [weak self, weak reading] value in
                    guard let reading else { return }
                    self?.open(value, reading)
                }
                reading.display(text)
                view = reading
            case .fence(let tag, let source):
                let panel = old as? BlockRow ?? BlockRow()
                panel.setWrapped(wrapped.contains(i))
                panel.toggleWrap = { [weak self] in self?.wrap(i) }
                let language = tag?.lowercased()
                let title: String
                switch language {
                case nil, "", "plain", "txt", "text", "plaintext": title = "Plain text"
                case "js", "javascript": title = "JavaScript"
                case "ts", "typescript": title = "TypeScript"
                case "json", "css", "html", "sql": title = language?.uppercased() ?? ""
                default: title = tag?.capitalized ?? "Plain text"
                }
                panel.show(.code(file: title, source: source), expanded: false, language: language)
                view = panel
            }
            if old !== view {
                old?.removeFromSuperview()
                if old != nil { pieces[i] = view } else { pieces.append(view) }
                addSubview(view)
            }
        }
    }

    func arrange(width: CGFloat) -> CGFloat {
        if let measured, measured.width == width { return measured.height }
        var y: CGFloat = 0
        for piece in pieces {
            if y > 0 { y += 18 }
            let height: CGFloat
            if let panel = piece as? BlockRow {
                height = panel.arrange(width: width)
            } else if let prose = piece as? Reading {
                height = prose.measure(width: width)
            } else {
                continue
            }
            piece.place(0, y, width, height)
            y += height
        }
        measured = (width, max(23, y))
        return max(23, y)
    }
}
