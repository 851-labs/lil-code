import AppKit

/// Stacks native groups in a flipped document. Call height(for:) with the
/// available width when sizing the document or embedding it in a preview.
public final class GroupedForm: Surface {
    @MainActor public struct Row {
        fileprivate let title: NSTextField
        fileprivate let trailing: NSView

        public init(_ title: String, trailing: NSView) {
            self.title = NSTextField(wrappingLabelWithString: title)
            self.title.font = .systemFont(ofSize: 13)
            self.trailing = trailing
            trailing.setAccessibilityTitleUIElement(self.title)
        }

        public init(_ title: String, value: String) {
            let field = label(value, 13, .secondaryLabelColor)
            field.alignment = .right
            self.init(title, trailing: field)
        }
    }

    public final class Section: Surface {
        private let heading = label("", 13, .labelColor, .semibold)
        private let box = NSBox()
        private let rows: [Row]
        private let rules: [NSBox]
        private let note: NSTextField

        public var header: String {
            get { heading.stringValue }
            set {
                heading.stringValue = newValue
                box.setAccessibilityLabel(newValue)
                needsLayout = true
                superview?.needsLayout = true
            }
        }

        public init(_ title: String, rows: [Row], footer: String = "") {
            self.rows = rows
            note = NSTextField(wrappingLabelWithString: footer)
            rules = rows.dropFirst().map { _ in
                let separator = NSBox()
                separator.boxType = .separator
                return separator
            }
            super.init()
            heading.stringValue = title
            box.titlePosition = .noTitle
            box.contentViewMargins = .zero
            box.contentView = Surface()
            box.setAccessibilityLabel(title)
            for row in rows { box.add(row.title, row.trailing) }
            for rule in rules { box.addSubview(rule) }
            note.font = .systemFont(ofSize: 11.5)
            note.textColor = .secondaryLabelColor
            add(heading, box, note)
        }
        public required init?(coder: NSCoder) { nil }

        private func textHeight(_ field: NSTextField, width: CGFloat) -> CGFloat {
            let size = NSSize(width: max(1, width), height: .greatestFiniteMagnitude)
            return ceil(field.cell?.cellSize(forBounds: NSRect(origin: .zero, size: size)).height ?? 0)
        }

        fileprivate func arrange(width: CGFloat, placing: Bool) -> CGFloat {
            let start: CGFloat = header.isEmpty ? 0 : 27
            let inset: CGFloat = 10
            let inner = max(0, width - 2 * inset)
            var y: CGFloat = 0
            for (index, row) in rows.enumerated() {
                let size = row.trailing.fittingSize
                let end = min(ceil(size.width), floor(inner * 0.55))
                let leading = max(0, inner - end - 12)
                let text = textHeight(row.title, width: leading)
                let height = max(38, text + 12, ceil(size.height) + 8)
                if placing {
                    row.title.place(inset, y + (height - text) / 2, leading, text)
                    row.trailing.place(width - inset - end, y + (height - size.height) / 2, end, size.height)
                    if index > 0 { rules[index - 1].place(inset, y, inner, 1) }
                }
                y += height
            }
            let footer = note.stringValue.isEmpty ? 0 : textHeight(note, width: inner)
            if placing {
                heading.isHidden = start == 0
                heading.place(8, 0, inner, 22)
                box.place(0, start, width, y)
                note.isHidden = footer == 0
                note.place(8, start + y + 8, inner, footer)
            }
            return start + y + (footer > 0 ? 8 + footer : 0)
        }

        public override func layout() {
            super.layout()
            _ = arrange(width: bounds.width, placing: true)
        }
    }

    private let sections: [Section]

    public init(_ sections: [Section]) {
        self.sections = sections
        super.init()
        for section in sections { addSubview(section) }
    }
    public required init?(coder: NSCoder) { nil }

    public func height(for width: CGFloat) -> CGFloat {
        sections.reduce(0) { $0 + $1.arrange(width: width, placing: false) }
            + CGFloat(max(0, sections.count - 1)) * 28
    }

    public override func layout() {
        super.layout()
        var y: CGFloat = 0
        for section in sections {
            let h = section.arrange(width: bounds.width, placing: false)
            section.place(0, y, bounds.width, h)
            section.needsLayout = true
            y += h + 28
        }
    }
}
