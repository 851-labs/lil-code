import AppKit
import LilCodeUI
import SourceHighlights

/// TextKit handles mouse selection, keyboard copy and VoiceOver for the transcript.
package final class Reading: NSTextView, NSTextViewDelegate, NSLayoutManagerDelegate, HoverTracking {
    static let chip = NSAttributedString.Key("LilCodeInlineCode")
    static let quoteDepth = NSAttributedString.Key("LilCodeQuoteDepth")
    static let rule = NSAttributedString.Key("LilCodeRule")
    var onLink: (String) -> Void = { _ in }
    private let drawsMarkdown: Bool
    private var hoveredLink: NSRange?
    private var tables: [MarkdownTable.Layout] = []

    package init(markdown: Bool = false) {
        drawsMarkdown = markdown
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
        delegate = self
        layout.delegate = self
        isAutomaticLinkDetectionEnabled = false
        if markdown {
            linkTextAttributes = [.foregroundColor: NSColor.linkColor, .cursor: NSCursor.pointingHand]
            addTrackingArea(
                NSTrackingArea(
                    rect: .zero,
                    options: [.activeInKeyWindow, .inVisibleRect, .mouseEnteredAndExited, .mouseMoved],
                    owner: self))
        }
    }
    required init?(coder: NSCoder) { nil }

    // TextKit puts line spacing below the glyphs and omits it on the last line.
    // Center the text inside the native selection without putting a raised
    // baseline in the attributed string copied to other apps.
    package nonisolated func layoutManager(
        _ manager: NSLayoutManager, shouldSetLineFragmentRect line: UnsafeMutablePointer<NSRect>,
        lineFragmentUsedRect used: UnsafeMutablePointer<NSRect>,
        baselineOffset baseline: UnsafeMutablePointer<CGFloat>,
        in container: NSTextContainer, forGlyphRange glyphs: NSRange
    ) -> Bool {
        guard glyphs.length > 0, let storage = manager.textStorage else { return false }
        let start = manager.characterIndexForGlyph(at: glyphs.location)
        guard start < storage.length,
            let style = storage.attribute(.paragraphStyle, at: start, effectiveRange: nil) as? NSParagraphStyle,
            style.lineSpacing > 0,
            let font = storage.attribute(.font, at: start, effectiveRange: nil) as? NSFont
        else { return false }

        let height = font.ascender - font.descender + style.lineSpacing
        let extra = max(0, height - used.pointee.height)
        line.pointee.size.height += extra
        used.pointee.size.height += extra
        // The selected area excludes paragraph spacing. Aim halfway between
        // the visual centers of capital and lowercase letters.
        let center = used.pointee.midY - line.pointee.minY
        baseline.pointee = center + (font.capHeight + font.xHeight) / 4
        return true
    }

    package func textView(_ textView: NSTextView, clickedOnLink link: Any, at charIndex: Int) -> Bool {
        if let value = link as? String { onLink(value) }
        return true
    }

    package func textView(_ textView: NSTextView, willDisplayToolTip tooltip: String, forCharacterAt index: Int)
        -> String?
    {
        guard let window, receivesHover(at: window.mouseLocationOutsideOfEventStream) else { return nil }
        return tooltip
    }

    // TextKit tracking areas can still fire when a picker covers the text.
    // Check the frontmost view before letting TextKit change the cursor.
    package override func cursorUpdate(with event: NSEvent) {
        guard receivesHover(at: event.locationInWindow) else { return }
        super.cursorUpdate(with: event)
    }

    package override func mouseEntered(with event: NSEvent) {
        guard receivesHover(at: event.locationInWindow) else { return cancelHover() }
        super.mouseEntered(with: event)
        updateLinkHover(event.locationInWindow)
    }

    package override func mouseMoved(with event: NSEvent) {
        guard receivesHover(at: event.locationInWindow) else { return cancelHover() }
        super.mouseMoved(with: event)
        updateLinkHover(event.locationInWindow)
    }

    package override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        cancelHover()
    }

    package override func viewWillMove(toWindow newWindow: NSWindow?) {
        cancelHover()
        super.viewWillMove(toWindow: newWindow)
    }

    package func cancelHover() {
        guard let range = hoveredLink else { return }
        hoveredLink = nil
        if NSMaxRange(range) <= (textStorage?.length ?? 0) {
            layoutManager?.removeTemporaryAttribute(.underlineStyle, forCharacterRange: range)
        }
    }

    private func updateLinkHover(_ location: NSPoint) {
        guard drawsMarkdown else { return }
        guard let range = linkRange(at: convert(location, from: nil)) else { return cancelHover() }
        guard range != hoveredLink else { return }
        cancelHover()
        hoveredLink = range
        layoutManager?.addTemporaryAttribute(
            .underlineStyle, value: NSUnderlineStyle.single.rawValue, forCharacterRange: range)
    }

    private func linkRange(at point: NSPoint) -> NSRange? {
        guard let layoutManager, let textContainer, let textStorage, textStorage.length > 0 else { return nil }
        let p = NSPoint(x: point.x - textContainerOrigin.x, y: point.y - textContainerOrigin.y)
        let glyph = layoutManager.glyphIndex(for: p, in: textContainer)
        // TextKit returns the nearest glyph even in the space after a line.
        guard glyph < layoutManager.numberOfGlyphs,
            layoutManager.boundingRect(forGlyphRange: NSRange(location: glyph, length: 1), in: textContainer)
                .contains(p)
        else { return nil }
        let index = layoutManager.characterIndexForGlyph(at: glyph)
        var range = NSRange()
        guard index < textStorage.length,
            textStorage.attribute(
                .link, at: index, longestEffectiveRange: &range,
                in: NSRange(location: 0, length: textStorage.length)) != nil
        else { return nil }
        return range
    }

    package override func writeSelection(to board: NSPasteboard, type: NSPasteboard.PasteboardType) -> Bool {
        // Preserve tab-separated cells for plain text. AppKit writes the native
        // table for rich text destinations and uses a legacy type for plain text.
        if drawsMarkdown, type == .string || type.rawValue == "NSStringPboardType", let storage = textStorage {
            var found = false
            let parts = selectedRanges.map { selection in
                let range = selection.rangeValue
                let text = NSMutableString(string: storage.mutableString.substring(with: range))
                storage.enumerateAttribute(MarkdownTable.separator, in: range) { value, span, _ in
                    guard value != nil else { return }
                    found = true
                    let local = NSRange(location: span.location - range.location, length: span.length)
                    text.replaceCharacters(in: local, with: String(repeating: "\t", count: span.length))
                }
                return text as String
            }
            if found { return board.setString(parts.joined(separator: "\n"), forType: type) }
        }
        return super.writeSelection(to: board, type: type)
    }

    package override func keyDown(with event: NSEvent) {
        // Let Tab traverse individual link spans in document order.
        if let storage = textStorage {
            let selection = selectedRange()
            if event.keyCode == 36 || event.keyCode == 76, selection.location < storage.length,
                let value = storage.attribute(.link, at: selection.location, effectiveRange: nil) as? String
            {
                onLink(value)
                return
            }
            if event.keyCode == 48 {
                let backwards = event.modifierFlags.contains(.shift)
                let range =
                    backwards
                    ? NSRange(location: 0, length: selection.location)
                    : NSRange(location: NSMaxRange(selection), length: storage.length - NSMaxRange(selection))
                var match: NSRange?
                storage.enumerateAttribute(.link, in: range, options: backwards ? .reverse : []) {
                    link, span, stop in
                    if link != nil {
                        match = span
                        stop.pointee = true
                    }
                }
                if let match {
                    setSelectedRange(match)
                    scrollRangeToVisible(match)
                } else if backwards {
                    window?.selectPreviousKeyView(self)
                } else {
                    window?.selectNextKeyView(self)
                }
                return
            }
        }
        super.keyDown(with: event)
    }

    package override func drawBackground(in rect: NSRect) {
        super.drawBackground(in: rect)
        guard drawsMarkdown, let layoutManager, let textContainer, let textStorage else { return }
        let glyphs = layoutManager.glyphRange(forBoundingRect: rect, in: textContainer)
        let characters = layoutManager.characterRange(forGlyphRange: glyphs, actualGlyphRange: nil)
        // Let TextKit lay out the paragraph, including the space before it.
        // Decorations stay aligned with their text when the column reflows.
        layoutManager.enumerateLineFragments(forGlyphRange: glyphs) { _, line, _, span, _ in
            let i = layoutManager.characterIndexForGlyph(at: span.location)
            guard i < textStorage.length else { return }
            NSColor.separatorColor.setFill()
            if let depth = textStorage.attribute(Self.quoteDepth, at: i, effectiveRange: nil) as? Int {
                for level in 0..<depth {
                    let x = CGFloat(level) * MarkdownText.quoteIndent
                    NSRect(x: x, y: line.minY, width: 2, height: line.height).fill()
                }
            }
            if textStorage.attribute(Self.rule, at: i, effectiveRange: nil) != nil {
                NSRect(x: line.minX, y: floor(line.midY), width: max(0, self.bounds.width - line.minX), height: 1)
                    .fill()
            }
        }
        textStorage.enumerateAttribute(Self.chip, in: characters) { value, range, _ in
            guard value != nil else { return }
            let span = layoutManager.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
            // Selection rectangles include the space below a wrapped line.
            // Keep the background on the code baseline, including inside headings.
            let font = ReplyFont.code
            let height = ceil(font.ascender - font.descender)
            NSColor.labelColor.withAlphaComponent(0.09).setFill()
            layoutManager.enumerateLineFragments(forGlyphRange: span) { line, _, _, glyphs, _ in
                let baseline = line.minY + layoutManager.location(forGlyphAt: glyphs.location).y
                layoutManager.enumerateEnclosingRects(
                    forGlyphRange: NSIntersectionRange(span, glyphs),
                    withinSelectedGlyphRange: NSRange(location: NSNotFound, length: 0), in: textContainer
                ) { box, _ in
                    let chip = NSRect(
                        x: box.minX - 2, y: baseline - ceil(font.ascender), width: box.width + 4, height: height)
                    NSBezierPath(roundedRect: chip, xRadius: 5, yRadius: 5).fill()
                }
            }
        }
    }

    /// Use the actual TextKit container for wrapping, list indents and paragraph gaps.
    package func measure(width: CGFloat) -> CGFloat {
        guard let layoutManager, let textContainer else { return 0 }
        if frame.width != width {
            for table in tables { table.fit(width: width) }
            setFrameSize(NSSize(width: width, height: frame.height))
        }
        layoutManager.ensureLayout(for: textContainer)
        return ceil(layoutManager.usedRect(for: textContainer).maxY)
    }

    /// Never transfer an active text selection, a hover or a link target
    /// between conversations. Rebinding finishes before the next draw.
    func prepareForReuse() -> Bool {
        guard window?.firstResponder !== self, selectedRanges.count == 1,
            selectedRange().length == 0, !hasMarkedText()
        else { return false }
        cancelHover()
        if selectedRange().location != 0 { setSelectedRange(NSRange(location: 0, length: 0)) }
        onLink = { _ in }
        return true
    }

    func display(_ text: NSAttributedString, keepingPrefix: Bool = false, tables: [MarkdownTable.Layout] = []) {
        guard let storage = textStorage else { return }
        if storage.length == text.length, string.utf8.elementsEqual(text.string.utf8), storage.isEqual(to: text) {
            return
        }
        cancelHover()
        let range = selectedRange()
        self.tables = tables
        for table in tables { table.fit(width: frame.width > 0 ? frame.width : Transcript.columnWidth) }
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

/// Text styles shared by the message renderer and its typography guide.
package enum ReplyFont {
    package static var body: NSFont { .preferredFont(forTextStyle: .body) }
    package static var tableHeading: NSFont { .systemFont(ofSize: body.pointSize, weight: .semibold) }
    package static var code: NSFont { .monospacedSystemFont(ofSize: body.pointSize, weight: .regular) }
    package static var filename: NSFont { .systemFont(ofSize: body.pointSize, weight: .medium) }
    static let lineSpacing: CGFloat = 7

    /// Keep the hierarchy relative to the surrounding reply, even at a larger body size.
    package static func heading(_ level: Int) -> NSFont {
        let extra: CGFloat
        switch level {
        case 1: extra = 6
        case 2: extra = 3
        case 3: extra = 2
        case 4: extra = 1
        default: extra = 0
        }
        return .systemFont(ofSize: body.pointSize + extra, weight: level == 6 ? .medium : .semibold)
    }
}

package enum Typeset {
    static func text(_ string: String, mono: Bool = false, color: NSColor = .textColor) -> NSAttributedString {
        let style = NSMutableParagraphStyle()
        if mono {
            style.minimumLineHeight = 20
        } else {
            style.lineSpacing = ReplyFont.lineSpacing
        }
        let face = mono ? ReplyFont.code : ReplyFont.body
        return NSAttributedString(
            string: string,
            attributes: [
                .font: face, .foregroundColor: color, .paragraphStyle: style,
            ])
    }

    // A short preview never waits on a long background scan.
    private static let preview = SourceHighlighter()

    package static func code(_ string: String, language: String) -> NSAttributedString {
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

package final class BlockRow: Surface {
    package let body = Reading()
    package private(set) lazy var codeScroll = HorizontalScrollView()
    private var measurement: (width: CGFloat, height: CGFloat)?
    private lazy var filename = NSTextField(labelWithString: "")
    private(set) lazy var copy = TranscriptButton("doc.on.doc", "Copy code")
    package private(set) lazy var wrap = TranscriptButton("arrow.turn.down.left", "Wrap lines")
    let panel = NSBox()
    private lazy var codeIcon = NSImageView()
    private var language: String?
    package private(set) var wrapped = false
    package var toggleWrap: () -> Void = {}
    private var content = NSAttributedString()
    private var block: Block?
    private var highlight: Task<Void, Never>?
    private var expanded = false
    package var toggle: () -> Void = {}

    package init() {
        super.init()
        panel.titlePosition = .noTitle
        panel.boxType = .custom
        // Applying an alpha resolves labelColor immediately. Defer it so a
        // reused row also follows the appearance of its destination window.
        panel.fillColor = NSColor(name: nil) { _ in NSColor.labelColor.withAlphaComponent(0.05) }
        panel.borderWidth = 0
        add(panel, body)
    }

    // A transcript can show dozens of plain prompts. Only a code listing
    // needs its own scroll view, filename and toolbar.
    private func installCodeControls() {
        guard codeScroll.superview == nil else { return }
        codeIcon.image = NSImage(
            systemSymbolName: "chevron.left.forwardslash.chevron.right", accessibilityDescription: nil)
        codeIcon.contentTintColor = .labelColor
        codeIcon.setAccessibilityElement(false)
        filename.font = ReplyFont.filename
        filename.lineBreakMode = .byTruncatingMiddle
        copy.invoke = { [weak self] in
            guard let self else { return }
            copy.copyText(body.string, name: "Copy code")
        }
        wrap.invoke = { [weak self] in self?.toggleWrap() }
        add(filename, codeIcon, wrap, copy, codeScroll)
    }

    private lazy var summary: ActionButton = {
        let summary = ActionButton()
        summary.isBordered = false
        summary.imagePosition = .imageLeading
        summary.alignment = .left
        summary.lineBreakMode = .byTruncatingTail
        summary.target = self
        summary.action = #selector(disclose)
        addSubview(summary)
        return summary
    }()
    required init?(coder: NSCoder) { nil }

    func preparePromptForReuse() -> Bool {
        guard case .prompt = block, body.prepareForReuse() else { return false }
        block = nil
        toggle = {}
        toggleWrap = {}
        return true
    }

    func clearPrompt() -> Bool {
        guard content.length <= 4096 else { return false }
        content = NSAttributedString()
        body.display(content)
        return true
    }

    func prepareFenceForReuse() -> Bool {
        guard case .code = block, copy.icon == "doc.on.doc",
            !copy.isHighlighted, !wrap.isHighlighted,
            window?.firstResponder !== copy, window?.firstResponder !== wrap,
            codeScroll.documentVisibleRect.minX == 0,
            body.prepareForReuse()
        else { return false }
        highlight?.cancel()
        highlight = nil
        block = nil
        toggleWrap = {}
        return true
    }

    @objc private func disclose() { toggle() }

    package func setWrapped(_ value: Bool) {
        guard wrapped != value else { return }
        wrapped = value
        measurement = nil
        wrap.contentTintColor = value ? .controlAccentColor : .labelColor
        wrap.setIcon("arrow.turn.down.left", value ? "Scroll long lines" : "Wrap lines")
        codeScroll.hasHorizontalScroller = !value
        if value { codeScroll.contentView.scroll(to: .zero) }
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

    package func show(_ block: Block, expanded: Bool, language: String? = nil) {
        guard self.language != language || self.expanded != expanded || !block.matchesForDisplay(self.block) else {
            return
        }
        self.language = language
        measurement = nil
        highlight?.cancel()
        highlight = nil
        let previous = self.block
        var keepColors = false
        self.block = block
        self.expanded = expanded
        panel.isHidden = true
        if case .activity = previous { summary.isHidden = true }
        body.isHidden = false
        if case .code = block {
            installCodeControls()
            codeScroll.isHidden = false
            if codeScroll.documentView !== body { codeScroll.documentView = body }
        } else if case .code = previous {
            filename.isHidden = true
            filename.toolTip = nil
            filename.stringValue = ""
            codeIcon.isHidden = true
            wrap.isHidden = true
            copy.isHidden = true
            codeScroll.isHidden = true
            codeScroll.documentView = nil
            addSubview(body)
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
            if let language = language ?? SourceHighlighter.language(forFilename: file) {
                content = styled(source, as: .file(language))
            } else {
                content = Typeset.text(source, mono: true)
            }
            panel.isHidden = false
            panel.cornerRadius = 20
            codeIcon.isHidden = false
            wrap.isHidden = false
            copy.contentTintColor = .labelColor
            wrap.contentTintColor = wrapped ? .controlAccentColor : .labelColor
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

    package func arrange(width w: CGFloat) -> CGFloat {
        if let measurement, measurement.width == w { return measurement.height }
        let height = layoutBlock(width: w)
        measurement = (w, height)
        return height
    }

    private func layoutBlock(width w: CGFloat) -> CGFloat {
        switch block {
        case .prompt:
            let maximum = max(1, floor(min(0.9 * w, max(0.70 * w, min(w - 40, 412)))) - 32)
            let width = min(maximum, Typeset.size(content, width: maximum).width)
            let font = ReplyFont.body
            let h = max(ceil(font.ascender - font.descender + font.leading), body.measure(width: width))
            // The last line now includes its share of the bubble's padding.
            let padding = 20 - ReplyFont.lineSpacing
            panel.place(w - width - 32, 0, width + 32, h + padding)
            // NSBox lets opposing arcs cross when the radius exceeds half the bubble.
            panel.cornerRadius = min(22, panel.bounds.height / 2, panel.bounds.width / 2)
            body.place(w - width - 16, floor(padding / 2), width, h)
            return h + padding
        case .code:
            let available = max(1, w - 40)
            let natural = wrapped ? available : Typeset.size(content, width: 1_000_000).width
            let width = max(available, natural)
            let h = max(20, body.measure(width: width))
            panel.place(0, 0, w, h + 62)
            codeIcon.place(20, 15, 18, 18)
            filename.place(48, 15, w - 132, 20)
            wrap.place(w - 76, 10, 28, 28)
            copy.place(w - 39, 10, 28, 28)
            codeScroll.place(20, 48, available, h + 8)
            body.place(0, 0, width, h)
            return h + 62
        case .activity:
            summary.place(0, 0, min(w, summary.fittingSize.width + 6), 26)
            if !expanded { return 26 }
            let h = Typeset.size(content, width: w - 24).height
            body.place(22, 30, w - 24, h)
            return h + 30
        default:
            let h = body.measure(width: w)
            body.place(0, 0, w, h)
            return h
        }
    }
}
