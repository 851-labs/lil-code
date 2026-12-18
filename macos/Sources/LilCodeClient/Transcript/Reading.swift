import AppKit
import LilCodeUI
import SourceHighlights

/// TextKit handles mouse selection, keyboard copy and VoiceOver for the transcript.
final class Reading: NSTextView {
    init() {
        let storage = NSTextStorage()
        let layout = NSLayoutManager()
        storage.addLayoutManager(layout)
        let container = NSTextContainer(containerSize: NSSize(width: 10, height: CGFloat.greatestFiniteMagnitude))
        layout.addTextContainer(container)
        super.init(frame: .zero, textContainer: container)
        isEditable = false
        isSelectable = true
        drawsBackground = false
        isHorizontallyResizable = false
        isVerticallyResizable = false
        textContainerInset = .zero
        textContainer?.lineFragmentPadding = 0
        textContainer?.widthTracksTextView = true
        textContainer?.heightTracksTextView = false
        textContainer?.containerSize.height = .greatestFiniteMagnitude
        focusRingType = .none
    }
    required init?(coder: NSCoder) { nil }

    func display(_ text: NSAttributedString, keepingPrefix: Bool = false) {
        guard let storage = textStorage else { return }
        if storage.length == text.length, string.utf8.elementsEqual(text.string.utf8), storage.isEqual(to: text) {
            return
        }
        let range = selectedRange()
        if keepingPrefix, storage.length < text.length {
            let suffix = NSRange(location: storage.length, length: text.length - storage.length)
            storage.append(text.attributedSubstring(from: suffix))
        } else {
            storage.setAttributedString(text)
        }
        if NSMaxRange(range) <= text.length { setSelectedRange(range) }
    }
}

extension Block {
    func matchesForDisplay(_ other: Block?) -> Bool {
        // Canonically equivalent spellings can have different UTF-16 offsets.
        if case .code(let file, let source) = self, case .code(let oldFile, let oldSource) = other {
            return file.utf8.elementsEqual(oldFile.utf8) && source.utf8.elementsEqual(oldSource.utf8)
        }
        if case .reply(let text) = self, case .reply(let oldText) = other {
            return text.utf8.elementsEqual(oldText.utf8)
        }
        return self == other
    }
}

private enum CodeTarget: Sendable {
    case file(String)
    case reply

    var language: String {
        switch self {
        case .file(let tag): tag
        case .reply: "markdown"
        }
    }

    var isReply: Bool {
        if case .reply = self { return true }
        return false
    }
}

enum Typeset {
    static func text(_ string: String, mono: Bool = false, color: NSColor = .textColor) -> NSAttributedString {
        let style = NSMutableParagraphStyle()
        style.lineSpacing = mono ? 4 : 5
        let face: NSFont = mono ? .monospacedSystemFont(ofSize: 13, weight: .regular) : .systemFont(ofSize: 15)
        return NSAttributedString(
            string: string,
            attributes: [
                .font: face, .foregroundColor: color, .paragraphStyle: style,
            ])
    }

    // A short preview never waits on a long background scan.
    private static let preview = SourceHighlighter()

    static func code(_ string: String, language: String) -> NSAttributedString {
        highlighted(string, as: .file(language))
    }

    fileprivate static func highlighted(
        _ string: String, as target: CodeTarget, highlighter: SourceHighlighter = preview
    ) -> NSAttributedString {
        let base = text(string, mono: !target.isReply)
        guard let spans = try? highlighter.highlight(string, language: target.language), !spans.isEmpty else {
            return base
        }
        var fences = ReplyFences()
        let reply: NSString? = target.isReply ? base.string as NSString : nil
        let result = NSMutableAttributedString(attributedString: base)
        result.beginEditing()
        defer { result.endEditing() }
        for (i, span) in spans.enumerated() {
            if i.isMultiple(of: 512), Task.isCancelled { return base }
            if let reply, !fences.includes(span, in: reply) { continue }
            let color: NSColor
            switch span.role {
            case .plain: continue
            case .keyword: color = .systemPink
            case .string: color = .systemRed
            case .number: color = .systemBlue
            case .type: color = .systemTeal
            case .call: color = .systemPurple
            case .comment: color = .secondaryLabelColor
            }
            result.addAttribute(.foregroundColor, value: color, range: span.range)
        }
        return result
    }

    static func size(_ value: NSAttributedString, width: CGFloat) -> CGSize {
        let rect = value.boundingRect(
            with: CGSize(width: max(1, width), height: CGFloat.greatestFiniteMagnitude),
            options: [.usesLineFragmentOrigin, .usesFontLeading])
        return CGSize(width: ceil(rect.width) + 1, height: ceil(rect.height) + 3)
    }
}

/// Large snapshots share a serial worker. The finished string transfers
/// to the row once, with no view or text storage crossing the actor boundary.
private actor CodeWorker {
    static let shared = CodeWorker()
    private let highlighter = SourceHighlighter()

    func format(_ source: String, as target: CodeTarget) -> sending NSAttributedString? {
        guard !Task.isCancelled else { return nil }
        return Typeset.highlighted(source, as: target, highlighter: highlighter)
    }
}

/// Preserve code indentation at narrow widths and pass vertical scrolling
/// through to the parent transcript.
private final class CodeScroll: NSScrollView {
    override func scrollWheel(with event: NSEvent) {
        if abs(event.scrollingDeltaY) > abs(event.scrollingDeltaX) {
            nextResponder?.scrollWheel(with: event)
        } else {
            super.scrollWheel(with: event)
        }
    }
}

final class BlockRow: Surface {
    let body = Reading()
    private let codeScroll = CodeScroll()
    private var measurement: (width: CGFloat, height: CGFloat)?
    private let summary = NSButton(title: "", target: nil, action: nil)
    private let filename = NSTextField(labelWithString: "")
    private let copy = NSButton()
    private let panel = NSBox()
    private let rule = NSBox()
    private var content = NSAttributedString()
    private var block: Block?
    private var highlight: Task<Void, Never>?
    private var expanded = false
    var toggle: () -> Void = {}

    init() {
        super.init()
        panel.titlePosition = .noTitle
        rule.boxType = .separator
        filename.textColor = .secondaryLabelColor
        filename.lineBreakMode = .byTruncatingMiddle
        summary.isBordered = false
        summary.imagePosition = .imageLeading
        summary.alignment = .left
        summary.lineBreakMode = .byTruncatingTail
        summary.target = self
        summary.action = #selector(disclose)
        copy.title = ""
        copy.image = NSImage(systemSymbolName: "doc.on.doc", accessibilityDescription: "Copy code")
        copy.imagePosition = .imageOnly
        copy.isBordered = false
        copy.toolTip = "Copy code"
        copy.setAccessibilityLabel("Copy code")
        copy.target = self
        copy.action = #selector(copyCode)
        // Use the enclosing system group as the code background.
        codeScroll.drawsBackground = false
        codeScroll.hasHorizontalScroller = true
        codeScroll.autohidesScrollers = true
        codeScroll.scrollerStyle = .overlay
        codeScroll.automaticallyAdjustsContentInsets = false
        add(panel, summary, filename, rule, copy, codeScroll, body)
    }
    required init?(coder: NSCoder) { nil }

    @objc private func disclose() { toggle() }

    @objc private func copyCode() {
        NSPasteboard.general.clearContents()
        guard NSPasteboard.general.setString(body.string, forType: .string) else { return }
        copy.image = NSImage(systemSymbolName: "checkmark", accessibilityDescription: "Copied")
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            self?.copy.image = NSImage(systemSymbolName: "doc.on.doc", accessibilityDescription: "Copy code")
        }
    }

    deinit { highlight?.cancel() }

    private func styled(_ source: String, as target: CodeTarget) -> NSAttributedString {
        switch target {
        case .reply:
            guard ReplyFences.possible(in: source) else { return Typeset.text(source) }
        case .file:
            guard source.utf8.count <= SourceHighlighter.maximumSourceBytes else {
                return Typeset.text(source, mono: true)
            }
        }
        if source.utf8.count <= 1024 { return Typeset.highlighted(source, as: target) }
        highlight = Task { [weak self] in
            guard let styled = await CodeWorker.shared.format(source, as: target),
                let self, !Task.isCancelled
            else { return }
            content = styled
            body.display(styled)
        }
        return Typeset.text(source, mono: !target.isReply)
    }

    func show(_ block: Block, expanded: Bool) {
        guard self.expanded != expanded || !block.matchesForDisplay(self.block) else { return }
        measurement = nil
        highlight?.cancel()
        highlight = nil
        let previous = self.block
        var keepColors = false
        self.block = block
        self.expanded = expanded
        panel.isHidden = true
        summary.isHidden = true
        filename.isHidden = true
        rule.isHidden = true
        copy.isHidden = true
        body.isHidden = false
        if case .code = block {
            codeScroll.isHidden = false
            if codeScroll.documentView !== body { codeScroll.documentView = body }
        } else {
            codeScroll.isHidden = true
            if body.superview !== self {
                codeScroll.documentView = nil
                addSubview(body)
            }
        }
        switch block {
        case .prompt(let text):
            content = Typeset.text(text)
            panel.isHidden = false
        case .reply(let text):
            content = styled(text, as: .reply)
            // While a longer reply is being scanned, keep the already visible
            // colors on an exact byte prefix. Only the new suffix starts plain.
            if highlight != nil, case .reply(var old) = previous, old.utf8.count < text.utf8.count {
                var next = text
                keepColors = next.withUTF8 { bytes in old.withUTF8 { bytes.starts(with: $0) } }
            }
        case .code(let file, let source):
            if let language = SourceHighlighter.language(forFilename: file) {
                content = styled(source, as: .file(language))
            } else {
                content = Typeset.text(source, mono: true)
            }
            panel.isHidden = false
            rule.isHidden = false
            copy.isHidden = false
            filename.isHidden = false
            filename.stringValue = file
            filename.toolTip = file
        case .activity(let title, let detail):
            summary.title = title
            summary.image = NSImage(
                systemSymbolName: expanded ? "chevron.down" : "chevron.right", accessibilityDescription: nil)
            summary.setAccessibilityLabel((expanded ? "Collapse " : "Expand ") + title)
            summary.setAccessibilityExpanded(expanded)
            summary.toolTip = expanded ? "Hide activity details" : "Show activity details"
            summary.isHidden = false
            body.isHidden = !expanded
            content = Typeset.text(detail, mono: true, color: .secondaryLabelColor)
        case .work(let work):
            switch work {
            case .progress(let text): content = Typeset.text(text)
            case .call(let call): content = Typeset.text(call.label, color: .secondaryLabelColor)
            case .compaction(let phase): content = Typeset.text(phase.label ?? "", color: .secondaryLabelColor)
            }
        case .status(let text):
            content = Typeset.text(text, color: .secondaryLabelColor)
        }
        body.display(content, keepingPrefix: keepColors)
    }

    func arrange(width w: CGFloat) -> CGFloat {
        if let measurement, measurement.width == w { return measurement.height }
        let height = layoutBlock(width: w)
        measurement = (w, height)
        return height
    }

    private func layoutBlock(width w: CGFloat) -> CGFloat {
        switch block {
        case .prompt:
            let size = Typeset.size(content, width: floor(w * 0.83) - 30)
            let width = size.width + 30
            panel.place(w - width, 0, width, size.height + 18)
            body.place(w - width + 15, 10, size.width, size.height)
            return size.height + 18
        case .code:
            let natural = Typeset.size(content, width: 10000)
            let h = natural.height
            panel.place(0, 0, w, h + 66)
            filename.place(14, 10, w - 62, 19)
            copy.place(w - 36, 4, 28, 28)
            rule.place(1, 36, w - 2, 1)
            codeScroll.place(16, 51, w - 32, h + 10)
            body.place(0, 0, max(natural.width + 2, w - 32), h)
            return h + 66
        case .activity:
            summary.place(0, 0, min(w, summary.fittingSize.width + 6), 26)
            if !expanded { return 26 }
            let h = Typeset.size(content, width: w - 24).height
            body.place(22, 30, w - 24, h)
            return h + 30
        default:
            let h = Typeset.size(content, width: w).height
            body.place(0, 0, w, h)
            return h
        }
    }
}
