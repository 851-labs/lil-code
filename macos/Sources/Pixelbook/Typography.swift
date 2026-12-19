import AppKit
import LilCodeClient
import LilCodeUI

extension ComponentStory {
    static let typography = ComponentStory(
        "typography", "Typography", "textformat",
        "Each style name uses its own font. Click a row to copy the Swift expression for that font.",
        variants: ["System text styles", "Lil Code", "Body and inline code", "Swift code"],
        keywords: [
            "NSFont", "size", "weight", "font", "footer", "heading", "subheading", "caption", "title", "monospace",
        ]
    ) { index in
        switch index {
        case 0: return TypeTable.example("System text styles", rows: TypeRow.preferred)
        case 1: return TypeTable.example("Lil Code", rows: TypeRow.application)
        case 2:
            return ReplyExample.make(
                """
                Keep the editor’s **selection** when switching threads. A range like `12..<19` points to the same passage when you come back.
                """)
        default:
            return ReplyExample.make(
                """
                ```swift
                struct Selection {
                    let thread: UUID
                    let range: NSRange

                    func contains(_ index: Int) -> Bool {
                        NSLocationInRange(index, range)
                    }
                }
                ```
                """)
        }
    }
}

struct TypeRow {
    let name: String
    let font: NSFont
    let token: String
    let weight: String
    let size: String
    var swift: String { "NSFont" + token }

    private init(_ name: String, _ font: NSFont, token: String? = nil) {
        self.name = name
        self.font = font
        weight = font.fontDescriptor.object(forKey: .face) as? String ?? "Regular"
        size = String(format: "%g", Double(font.pointSize))
        if let token {
            self.token = token
        } else {
            // The displayed face can be localized. Swift needs a stable identifier.
            let traits = font.fontDescriptor.object(forKey: .traits) as? [NSFontDescriptor.TraitKey: Any]
            let value = (traits?[.weight] as? NSNumber)?.doubleValue ?? 0
            let weights: [(NSFont.Weight, String)] = [
                (.regular, "regular"), (.medium, "medium"), (.semibold, "semibold"), (.bold, "bold"),
            ]
            let key = weights.min { abs($0.0.rawValue - value) < abs($1.0.rawValue - value) }?.1 ?? "regular"
            let kind = font.isFixedPitch ? "monospacedSystemFont" : "systemFont"
            self.token = ".\(kind)(ofSize: \(size), weight: .\(key))"
        }
    }

    private init(_ name: String, _ style: NSFont.TextStyle, _ key: String) {
        self.init(name, .preferredFont(forTextStyle: style), token: ".preferredFont(forTextStyle: .\(key))")
    }

    static var preferred: [Self] {
        [
            .init("Large Title", .largeTitle, "largeTitle"), .init("Title 1", .title1, "title1"),
            .init("Title 2", .title2, "title2"), .init("Title 3", .title3, "title3"),
            .init("Headline", .headline, "headline"), .init("Subheadline", .subheadline, "subheadline"),
            .init("Body", .body, "body"), .init("Callout", .callout, "callout"),
            .init("Footnote", .footnote, "footnote"), .init("Caption 1", .caption1, "caption1"),
            .init("Caption 2", .caption2, "caption2"),
        ]
    }

    static var application: [Self] {
        [
            .init("Reply heading", ReplyFont.heading), .init("Reply subheading", ReplyFont.subheading),
            .init("Reply body", ReplyFont.body), .init("Table heading", ReplyFont.tableHeading),
            .init("Code", ReplyFont.code), .init("Code header", ReplyFont.filename),
            .init("Composer", .body, "body"), .init("Turn footer", .headline, "headline"),
            .init("Sidebar item", .systemFont(ofSize: NSFont.systemFontSize)),
            .init("Sidebar heading", .systemFont(ofSize: NSFont.smallSystemFontSize, weight: .semibold)),
            .init("Form heading", .systemFont(ofSize: 13, weight: .semibold)),
            .init("Form row", .systemFont(ofSize: 13)), .init("Form footer", .systemFont(ofSize: 11.5)),
        ]
    }
}

final class TypeTable: ReferenceTable, NSTableViewDelegate {
    let rows: [TypeRow]

    static func example(_ title: String, rows: [TypeRow]) -> ComponentExample {
        let table = TypeTable(title, rows: rows)
        let example = ComponentExample(table, widths: 300...ComponentExample.columnWidth) { _, _ in table.height }
        table.copied = { [weak example] _ in example?.didChange("Copied Swift") }
        return example
    }

    private init(_ name: String, rows: [TypeRow]) {
        self.rows = rows
        let height = rows.map { ceil($0.font.ascender - $0.font.descender + $0.font.leading) }.max() ?? 0
        super.init(
            name, titles: ["Style", "NSFont", "Size", "Weight"], rows: rows.count, rowHeight: max(37, height + 10)
        ) { width in
            let compact = width < 720
            let size: CGFloat = 62
            let weight: CGFloat = compact ? 78 : 84
            let available = max(0, width - size - weight)
            let name = compact ? available : min(194, floor(width * 0.24))
            return [name, available - name, size, weight]
        }
        table.delegate = self
        copyValue = { [weak self] index in self?.rows[index].swift }
    }
    required init?(coder: NSCoder) { nil }

    func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
        guard let column else { return nil }
        let entry = rows[row]
        let value: NSTextField
        switch column {
        case table.tableColumns[0]:
            value = Chrome.label(entry.name)
            value.font = entry.font
        case table.tableColumns[1]:
            value = Chrome.label(entry.token, color: .secondaryLabelColor)
            value.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
        case table.tableColumns[2]:
            value = Chrome.label(entry.size + " pt")
            value.font = .monospacedDigitSystemFont(ofSize: 12, weight: .regular)
        default:
            value = Chrome.label(entry.weight, 12)
            value.alignment = .right
        }
        value.toolTip = entry.swift
        return cell(value, in: column, inset: column === table.tableColumns[0] ? 4 : 0)
    }
}
