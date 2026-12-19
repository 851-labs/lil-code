import AppKit
import LilCodeClient
import LilCodeUI

/// A section owns a live example. The heading and its result stay together
/// while controls in other sections are edited, expanded or reset.
@MainActor final class GuideSection {
    let view = Surface()
    private(set) var example: ComponentExample
    let resetButton: Tool?
    let heading: NSTextField
    let feedback = Chrome.label("", 12, color: .secondaryLabelColor)
    private let note: NSTextField
    let preview = ExampleFrame()
    let code: SourcePreview?
    private let wide: HorizontalPreview?
    private var timeout: Task<Void, Never>?

    init(title: String, example: ComponentExample, framed: Bool, source: String?) {
        let reset: Tool? =
            example.hasResettableState ? .circular("arrow.counterclockwise", tip: "Reset example") : nil
        if !title.isEmpty { reset?.setAccessibilityLabel("Reset \(title)") }
        resetButton = reset
        code = source.map { SourcePreview($0, name: title, reset: reset) }
        self.example = example
        heading = Chrome.label(title, 17, weight: .semibold)
        note = Chrome.paragraph(example.note)
        wide = example.widths.lowerBound > 480 ? HorizontalPreview() : nil
        preview.framed = framed
        heading.isHidden = title.isEmpty
        if !title.isEmpty {
            view.setAccessibilityElement(true)
            view.setAccessibilityRole(.group)
            view.setAccessibilityLabel(title)
        }
        feedback.alignment = .right
        note.isHidden = note.stringValue.isEmpty
        view.add(heading, note, feedback, preview)
        if let wide { preview.addSubview(wide) }
        if let code {
            preview.addSubview(code)
            code.onToggle = { [weak self] in self?.example.needsMeasurement() }
        } else if let reset, !title.isEmpty {
            view.addSubview(reset)
        }
        attach()
    }

    private func attach() {
        if let wide {
            wide.documentView = example.view
        } else {
            preview.addSubview(example.view, positioned: .below, relativeTo: code)
        }
        example.didChange = { [weak self] in self?.report($0) }
    }

    /// Only the running sample changes. Keep the code disclosure, selected
    /// text, reset button and its keyboard focus where they are.
    func replace(with fresh: ComponentExample) {
        detach()
        feedback.stringValue = ""
        feedback.toolTip = nil
        example = fresh
        attach()
    }

    private func detach() {
        timeout?.cancel()
        example.didChange = { _ in }
        example.needsMeasurement = {}
        example.stop()
        if let wide { wide.documentView = nil } else { example.view.removeFromSuperview() }
    }

    func stop() {
        detach()
        resetButton?.invoke = {}
        resetButton?.removeFromSuperview()
        view.removeFromSuperview()
    }

    private func report(_ text: String) {
        feedback.stringValue = text
        feedback.toolTip = text
        timeout?.cancel()
        timeout = Task { [weak self] in
            try? await Task.sleep(for: .seconds(2.5))
            guard !Task.isCancelled else { return }
            self?.feedback.stringValue = ""
            self?.feedback.toolTip = nil
        }
    }

    func arrange(width: CGFloat, available: CGFloat) -> CGFloat {
        var y: CGFloat = 0
        let hasReset = resetButton?.superview === view
        let end = hasReset ? width - 44 : width
        let titleWidth = heading.isHidden ? 0 : min(ceil(heading.fittingSize.width), end)
        let inset: CGFloat = hasReset ? 5 : 0
        heading.place(0, inset, titleWidth, 23)
        feedback.place(titleWidth + 12, inset + 2, max(0, end - titleWidth - 12), 20)
        if hasReset { resetButton?.place(width - 34, 0, 34, 34) }
        if !heading.isHidden { y += hasReset ? 34 : 23 }
        if !note.isHidden {
            y += 5
            y += Chrome.placeParagraph(note, at: y, width: width)
        }
        if y > 0 { y += 14 }

        let padding: CGFloat = preview.framed ? (width < 580 ? 16 : 24) : 0
        let inner = width - 2 * padding
        let w = min(example.widths.upperBound, max(example.widths.lowerBound, inner))
        let h = example.height(width: w, available: max(0, available - 2 * padding))
        let height = preview.framed ? max(100, h + 2 * padding) : h
        let extra = code?.arrange(width: width - 2) ?? 0
        preview.place(0, y, width, height + extra)
        code?.place(1, height, width - 2, extra - 1)

        let visibleWidth = min(w, inner)
        let x = floor((width - visibleWidth) / 2)
        let top = floor((height - h) / 2)
        if let wide {
            example.view.place(0, 0, w, h)
            wide.place(x, top, visibleWidth, h)
        } else {
            example.view.place(x, top, w, h)
        }
        return y + height + extra
    }
}

/// Keep the live example on its own background. The outline follows the
/// window appearance and leaves room for focus rings and glass shadows.
final class ExampleFrame: Surface {
    var framed = true

    override func draw(_ dirtyRect: NSRect) {
        guard framed else { return }
        let border = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 12, yRadius: 12)
        NSColor.separatorColor.setStroke()
        border.lineWidth = 1
        border.stroke()
    }
}

/// Only a complete example window can be wider than the narrowest page.
/// Keep its horizontal scrolling local, leaving the surrounding text in place.
private final class HorizontalPreview: NSScrollView {
    init() {
        super.init(frame: .zero)
        drawsBackground = false
        hasHorizontalScroller = true
        autohidesScrollers = true
        scrollerStyle = .overlay
        automaticallyAdjustsContentInsets = false
    }
    required init?(coder: NSCoder) { nil }
    override func scrollWheel(with event: NSEvent) {
        if abs(event.scrollingDeltaY) > abs(event.scrollingDeltaX) {
            nextResponder?.scrollWheel(with: event)
        } else {
            super.scrollWheel(with: event)
        }
    }
}

extension Chrome {
    static func paragraph(_ text: String, size: CGFloat = NSFont.systemFontSize) -> NSTextField {
        let field = NSTextField(wrappingLabelWithString: text)
        field.font = .systemFont(ofSize: size)
        field.textColor = .secondaryLabelColor
        return field
    }

    static func placeParagraph(_ field: NSTextField, at y: CGFloat, width: CGFloat) -> CGFloat {
        field.preferredMaxLayoutWidth = width
        let height = ceil(field.fittingSize.height)
        field.place(0, y, width, height)
        return height
    }
}
