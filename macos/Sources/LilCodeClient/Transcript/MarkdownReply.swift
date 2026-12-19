import AppKit
import LilCodeUI
import MarkdownBlocks

/// Keep contiguous prose in a single selectable TextKit view. Only a fence
/// interrupts selection. Appending to a reply reuses its existing views.
final class MarkdownReply: Surface {
    private var original: String?
    private var assetRevision: UUID?
    private var pending: Task<Void, Never>?
    private var measured: (width: CGFloat, count: Int)?
    private var streaming = false
    private var formatted: (document: MarkdownDocument, boundary: MarkdownText.Boundary)?
    private(set) var pieces = [NSView]()
    private var wrapped = Set<Int>()
    var open: (String, Reading) -> Void = { _, _ in }
    var wrap: (Int) -> Void = { _ in }
    var resized: () -> Void = {}

    deinit { pending?.cancel() }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        formatted = nil
        measured = nil
    }

    func show(_ source: String, assets: TranscriptAssets, wraps: Set<Int>, streaming: Bool = false) {
        self.streaming = streaming
        if !streaming || assetRevision != assets.revision { formatted = nil }
        if wraps != wrapped {
            wrapped = wraps
            measured = nil
            for (i, view) in pieces.enumerated() {
                (view as? BlockRow)?.setWrapped(wrapped.contains(i))
            }
        }
        if let original, assetRevision == assets.revision, source.utf8.elementsEqual(original.utf8) { return }
        original = source
        assetRevision = assets.revision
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
        // A late definition can restyle earlier text. Compare the parsed
        // snapshots and require a fence to still end the same prose run.
        var start: MarkdownText.Boundary?
        if let formatted, document.blocks.indices.contains(formatted.boundary.block),
            case .code = document.blocks[formatted.boundary.block].kind,
            document.sharedPrefix(with: formatted.document).blocks >= formatted.boundary.block
        {
            start = formatted.boundary
        }
        let (parts, boundary) = MarkdownText(document: document, assets: assets).parts(after: start)
        formatted = streaming ? boundary.map { (document, $0) } : nil
        let kept = start?.piece ?? 0
        if let prior = measured { measured = (prior.width, min(prior.count, kept)) }
        while pieces.count > kept + parts.count { pieces.removeLast().removeFromSuperview() }
        for (offset, part) in parts.enumerated() {
            let i = kept + offset
            let old = i < pieces.count ? pieces[i] : nil
            let view: NSView
            switch part {
            case .prose(let text):
                let reading = old as? Reading ?? Reading()
                reading.drawsMarkdown = true
                reading.onLink = { [weak self, weak reading] value in
                    guard let reading else { return }
                    self?.open(value, reading)
                }
                reading.display(text)
                view = reading
            case .fence(let tag, let source):
                let panel = old as? BlockRow ?? BlockRow()
                // All panel controls fit inside its bounds. Let AppKit skip
                // redrawing offscreen buttons when the reply grows.
                if old !== panel { panel.clipsToBounds = true }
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
        let kept = measured?.width == width ? measured?.count ?? 0 : 0
        var y: CGFloat = kept > 0 ? pieces[kept - 1].frame.maxY : 0
        for piece in pieces.dropFirst(kept) {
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
        measured = (width, pieces.count)
        return max(23, y)
    }
}
