import AppKit
import LilCodeUI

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

    func display(_ text: NSAttributedString) {
        if string == text.string, textStorage?.isEqual(to: text) == true { return }
        let range = selectedRange()
        textStorage?.setAttributedString(text)
        if NSMaxRange(range) <= text.length { setSelectedRange(range) }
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

    private static let syntax = [
        #"\b(func|let|guard|else|return|in|var|if|struct|enum|case)\b"#,
        #"\b[A-Z]\w*\b"#, #"\b[a-z]\w*(?=\()"#, #"//[^\n]*"#,
    ].map { try! NSRegularExpression(pattern: $0) }

    static func highlights(_ string: String) -> [[NSRange]] {
        let range = NSRange(string.startIndex..., in: string)
        return syntax.map { expression in
            expression.matches(in: string, range: range).map(\.range)
        }
    }

    static func swift(_ string: String, spans: [[NSRange]]? = nil) -> NSAttributedString {
        let result = NSMutableAttributedString(attributedString: text(string, mono: true))
        let palette: [NSColor] = [.systemPurple, .systemTeal, .systemBlue, .secondaryLabelColor]
        result.beginEditing()
        for (ink, matches) in zip(palette, spans ?? highlights(string)) {
            for range in matches { result.addAttribute(.foregroundColor, value: ink, range: range) }
        }
        result.endEditing()
        return result
    }

    static func size(_ value: NSAttributedString, width: CGFloat) -> CGSize {
        let rect = value.boundingRect(
            with: CGSize(width: max(1, width), height: CGFloat.greatestFiniteMagnitude),
            options: [.usesLineFragmentOrigin, .usesFontLeading])
        return CGSize(width: ceil(rect.width) + 1, height: ceil(rect.height) + 3)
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

    func show(_ block: Block, expanded: Bool) {
        guard self.block != block || self.expanded != expanded else { return }
        measurement = nil
        highlight?.cancel()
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
            content = Typeset.text(text)
        case .code(let file, let source):
            if file.hasSuffix(".swift") && source.utf8.count > 1024 {
                content = Typeset.text(source, mono: true)
                highlight = Task { [weak self] in
                    guard self != nil, !Task.isCancelled else { return }
                    let spans = await Task.detached(priority: .userInitiated) { Typeset.highlights(source) }.value
                    guard let self, !Task.isCancelled else { return }
                    content = Typeset.swift(source, spans: spans)
                    body.display(content)
                }
            } else {
                content = file.hasSuffix(".swift") ? Typeset.swift(source) : Typeset.text(source, mono: true)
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
        case .status(let text):
            content = Typeset.text(text, color: .secondaryLabelColor)
        }
        body.display(content)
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
