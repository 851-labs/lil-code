import AppKit
import LilCodeClient
import LilCodeUI

/// A section owns a live example. The heading and its result stay together
/// while controls in other sections are edited, expanded or reset.
@MainActor final class GuideSection {
    let view = Surface()
    let example: ComponentExample
    let heading: NSTextField
    let feedback = Chrome.label("", 12, color: .secondaryLabelColor)
    private let note: NSTextField
    private let rule = Chrome.separator()
    private let wide: HorizontalPreview?
    private var timeout: Task<Void, Never>?

    init(title: String, example: ComponentExample, divided: Bool) {
        self.example = example
        heading = Chrome.label(title, 17, weight: .semibold)
        note = Chrome.paragraph(example.note)
        wide = example.widths.lowerBound > 480 ? HorizontalPreview() : nil
        rule.isHidden = !divided
        heading.isHidden = title.isEmpty
        if !title.isEmpty {
            view.setAccessibilityElement(true)
            view.setAccessibilityRole(.group)
            view.setAccessibilityLabel(title)
        }
        feedback.alignment = .right
        note.isHidden = note.stringValue.isEmpty
        view.add(rule, heading, note, feedback)
        if let wide {
            wide.documentView = example.view
            view.addSubview(wide)
        } else {
            view.addSubview(example.view)
        }
        example.didChange = { [weak self] in self?.report($0) }
    }

    func stop() {
        timeout?.cancel()
        example.didChange = { _ in }
        example.needsMeasurement = {}
        example.stop()
        example.view.removeFromSuperview()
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
        if !rule.isHidden {
            rule.place(0, 0, width, 1)
            y = 25
        }
        let titleWidth = heading.isHidden ? 0 : min(ceil(heading.fittingSize.width), width)
        heading.place(0, y, titleWidth, 23)
        feedback.place(titleWidth + 12, y + 2, width - titleWidth - 12, 20)
        if !heading.isHidden { y += 23 }
        if !note.isHidden {
            y += 5
            y += Chrome.placeParagraph(note, at: y, width: width)
        }
        if y > 0 { y += 17 }
        let w = max(example.widths.lowerBound, min(width, example.widths.upperBound))
        let h = example.height(width: w, available: available)
        if let wide {
            example.view.place(0, 0, w, h)
            wide.place(0, y, width, h)
        } else {
            example.view.place(0, y, w, h)
        }
        return y + h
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
