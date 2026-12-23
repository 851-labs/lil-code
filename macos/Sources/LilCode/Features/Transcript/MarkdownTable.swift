import AppKit
import MarkdownBlocks

/// TextKit lays out one paragraph per cell in the same selectable text view as
/// the surrounding reply. Measure the styled cells before attaching any blocks.
@MainActor
struct MarkdownTable {
    static let separator = NSAttributedString.Key("LilCodeTableSeparator")
    private var rows: [[NSMutableAttributedString]] = []
    private var columns: [Column] = []
    private(set) var layouts: [Layout] = []

    fileprivate struct Column {
        let alignment: NSTextAlignment
        var ideal: CGFloat = 80
        var minimum: CGFloat = 44
        var blocks: [NSTextTableBlock] = []

        // Prefer the full label on a wide line and leave room for headers and
        // long words before giving spare width to descriptions.
        @MainActor mutating func measure(_ text: NSAttributedString, header: Bool) {
            let width = ceil(text.size().width) + 1
            ideal = max(ideal, min(Transcript.columnWidth, width))
            guard minimum < 128, minimum < width else { return }
            var short = width
            if !header {
                let value = text.string
                let words = value.split(whereSeparator: \.isWhitespace)
                if words.count > 1, let longest = words.max(by: { $0.utf16.count < $1.utf16.count }) {
                    let range = NSRange(longest.startIndex..<longest.endIndex, in: value)
                    short = ceil(text.attributedSubstring(from: range).size().width) + 2
                }
            }
            minimum = max(minimum, min(128, short))
        }
    }

    struct Layout {
        fileprivate let columns: [Column]

        // The view owns each table. Update its blocks before TextKit reflows the
        // container, without rebuilding the reply or disturbing the selection.
        @MainActor func fit(width: CGFloat) {
            // Divide whole points from the remaining space. Rounding each
            // column independently can steal a point from the last column
            // and make text wrap as the window gets wider.
            let spaces = CGFloat(columns.count - 1)
            var gaps = min(22 * spaces, floor(width * min(0.03 * spaces, 0.18)))
            var available = max(1, floor(width) - gaps)
            var minimum = columns.reduce(0) { $0 + $1.minimum }
            var ideal = columns.reduce(0) { $0 + $1.ideal }
            for (i, column) in columns.dropLast().enumerated() {
                let count = CGFloat(columns.count - i)
                let gap = ceil(gaps / (count - 1))
                let size: CGFloat
                if available >= ideal {
                    size = column.ideal + (available - ideal) / count
                } else if available <= minimum {
                    size = column.minimum * available / minimum
                } else {
                    let progress = (available - minimum) / (ideal - minimum)
                    size = column.minimum + (column.ideal - column.minimum) * progress
                }
                let allocated = max(1, floor(size))
                for cell in column.blocks {
                    cell.setContentWidth(allocated, type: .absoluteValueType)
                    cell.setWidth(gap, type: .absoluteValueType, for: .padding, edge: .maxX)
                }
                gaps -= gap
                available -= allocated
                minimum -= column.minimum
                ideal -= column.ideal
            }
        }
    }

    mutating func add(_ cells: [MarkdownCell], render: (NSRange) -> NSMutableAttributedString) {
        let header = rows.isEmpty
        if header {
            columns = cells.map { cell in
                let alignment: NSTextAlignment =
                    switch cell.alignment {
                    case .center: .center
                    case .right: .right
                    case .left: .left
                    case .unspecified: .natural
                    }
                return Column(alignment: alignment)
            }
        }
        let row = cells.enumerated().map { column, cell in
            let text = render(cell.range)
            columns[column].measure(text, header: header)
            return text
        }
        rows.append(row)
    }

    mutating func flush(into prose: NSMutableAttributedString, final: Bool = false) {
        guard !columns.isEmpty else { return }
        let grid = NSTextTable()
        grid.numberOfColumns = columns.count
        grid.setContentWidth(100, type: .percentageValueType)
        for (i, row) in rows.enumerated() {
            for (j, text) in row.enumerated() {
                let cell = NSTextTableBlock(
                    table: grid, startingRow: i, rowSpan: 1, startingColumn: j, columnSpan: 1)
                cell.verticalAlignment = .top
                if i > 0 {
                    // The text already contributes the line spacing below the baseline.
                    cell.setWidth(12, type: .absoluteValueType, for: .padding, edge: .minY)
                    cell.setWidth(
                        max(0, 12 - ReplyFont.lineSpacing), type: .absoluteValueType, for: .padding, edge: .maxY)
                }
                if i < rows.count - 1 {
                    cell.setWidth(1, type: .absoluteValueType, for: .border, edge: .maxY)
                    cell.setBorderColor(i == 0 ? .separatorColor : NSColor(white: 0.5, alpha: 0.12), for: .maxY)
                }
                if j < row.count - 1 {
                    // The last column absorbs rounding to reach the trailing edge.
                    columns[j].blocks.append(cell)
                    text.addAttribute(
                        Self.separator, value: true, range: NSRange(location: text.length - 1, length: 1))
                } else if final && i == rows.count - 1 && text.length > 1 {
                    text.deleteCharacters(in: NSRange(location: text.length - 1, length: 1))
                }
                let style = NSMutableParagraphStyle()
                if let base = text.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle {
                    style.setParagraphStyle(base)
                }
                style.alignment = columns[j].alignment
                style.textBlocks = [cell]
                text.addAttribute(.paragraphStyle, value: style, range: NSRange(location: 0, length: text.length))
                prose.append(text)
            }
        }
        layouts.append(Layout(columns: columns))
        columns = []
        rows.removeAll(keepingCapacity: true)
    }
}
