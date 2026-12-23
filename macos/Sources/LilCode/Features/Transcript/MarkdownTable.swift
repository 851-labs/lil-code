import AppKit
import MarkdownBlocks

/// TextKit lays out one paragraph per cell in the same selectable text view as
/// the surrounding reply. Measure the styled cells before attaching any blocks.
@MainActor
struct MarkdownTable {
    static let separator = NSAttributedString.Key("LilCodeTableSeparator")
    private var rows: [[NSMutableAttributedString]] = []
    private var widths: [CGFloat] = []
    private var alignments: [NSTextAlignment] = []

    mutating func add(_ cells: [MarkdownCell], render: (NSRange) -> NSMutableAttributedString) {
        if rows.isEmpty {
            // Preserve the 100 pt spacing of the compact example (80 + 20).
            widths = Array(repeating: 80, count: cells.count)
            alignments = cells.map {
                switch $0.alignment {
                case .center: .center
                case .right: .right
                case .left: .left
                case .unspecified: .natural
                }
            }
        }
        let row = cells.enumerated().map { column, cell in
            let text = render(cell.range)
            if widths[column] < Transcript.columnWidth {
                widths[column] = min(Transcript.columnWidth, max(widths[column], ceil(text.size().width) + 1))
            }
            return text
        }
        rows.append(row)
    }

    mutating func flush(into prose: NSMutableAttributedString, final: Bool = false) {
        guard !rows.isEmpty else { return }
        let grid = NSTextTable()
        grid.numberOfColumns = widths.count
        for (i, row) in rows.enumerated() {
            for (j, text) in row.enumerated() {
                let cell = NSTextTableBlock(
                    table: grid, startingRow: i, rowSpan: 1, startingColumn: j, columnSpan: 1)
                cell.verticalAlignment = .top
                // TextKit shrinks the measured widths together in a narrow pane.
                cell.setContentWidth(widths[j], type: .absoluteValueType)
                if j < row.count - 1 {
                    cell.setWidth(20, type: .absoluteValueType, for: .padding, edge: .maxX)
                    text.addAttribute(
                        Self.separator, value: true, range: NSRange(location: text.length - 1, length: 1))
                } else if final && i == rows.count - 1 && text.length > 1 {
                    text.deleteCharacters(in: NSRange(location: text.length - 1, length: 1))
                }
                let style = NSMutableParagraphStyle()
                if let base = text.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle {
                    style.setParagraphStyle(base)
                }
                style.alignment = alignments[j]
                style.textBlocks = [cell]
                text.addAttribute(.paragraphStyle, value: style, range: NSRange(location: 0, length: text.length))
                prose.append(text)
            }
        }
        self = MarkdownTable()
    }
}
