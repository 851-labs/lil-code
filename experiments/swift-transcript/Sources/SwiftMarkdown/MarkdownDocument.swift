import Foundation

/// A single Markdown reply. Every range addresses UTF-16 code units in `text`.
public struct MarkdownDocument: Sendable, Equatable {
    /// Plain display text, with one newline between adjacent blocks.
    public let text: String
    public let blocks: [MarkdownBlock]
    /// Inline spans in opening order. Nested styles can overlap.
    public let inlines: [MarkdownInline]
}

public struct MarkdownBlock: Sendable, Equatable {
    public enum Kind: Sendable, Equatable {
        case paragraph
        case heading(level: Int)
        /// The first word and full fence info string. Indented blocks have no language.
        case code(language: String?, info: String)
        /// Cells are separated by a tab in the display text.
        case tableRow(header: Bool, cells: [MarkdownCell])
        case thematicBreak
    }

    public let kind: Kind
    /// Excludes the separator between blocks and the final newline MD4C adds to code.
    public let range: NSRange
    public let quoteDepth: Int
    public let listDepth: Int
    /// The first block of a list item carries its marker, e.g. "•" or "3.".
    /// Markers and task checkboxes are not included in the display text.
    public let listMarker: String?
    public let taskChecked: Bool?
}

public struct MarkdownCell: Sendable, Equatable {
    public enum Alignment: Sendable, Equatable {
        case unspecified, left, center, right
    }

    public let range: NSRange
    public let alignment: Alignment
}

public struct MarkdownInline: Sendable, Equatable {
    public enum Kind: Sendable, Equatable {
        case emphasis, strong, code, strikethrough
        /// Untrusted metadata. The parser never opens or loads a destination.
        case link(destination: String)
    }

    public let kind: Kind
    public let range: NSRange
}
