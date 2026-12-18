import Foundation
import SourceHighlights

/// In raw assistant replies, Pierre's Markdown lexer already dispatches to
/// each fence's language and reports spans in the original UTF-16 coordinates.
/// Use its delimiter tokens to confine colors to the bodies. Keep prose,
/// Markdown syntax, copyable text and the measured font exactly as supplied.
struct ReplyFences {
    // Every triple contains the probed byte. Skip three only when that
    // byte cannot be part of either marker. Leave recognition to Pierre.
    static func possible(in source: String) -> Bool {
        guard source.utf8.count <= SourceHighlighter.maximumSourceBytes else { return false }
        var source = source
        return source.withUTF8 { bytes in
            var i = 2
            while i < bytes.count {
                let byte = bytes[i]
                if byte == UInt8(ascii: "`") || byte == UInt8(ascii: "~") {
                    if bytes[i - 1] == byte && bytes[i - 2] == byte { return true }
                    i += 1
                } else {
                    i += 3
                }
            }
            return false
        }
    }

    private var marker: unichar = 0
    private var width = 0

    mutating func includes(_ span: Highlight, in text: NSString) -> Bool {
        guard span.role == .comment else { return width > 0 }
        let range = span.range
        guard range.length >= 3, span.name == "punctuation.delimiter" else {
            return width > 0 && span.name != "punctuation.markup"
        }
        var index = range.location
        let end = range.upperBound
        while index < end, [32, 9].contains(text.character(at: index)) {
            index += 1
        }
        guard end - index >= 3 else { return width > 0 }
        let unit = text.character(at: index)
        guard unit == UInt8(ascii: "`") || unit == UInt8(ascii: "~") else { return width > 0 }
        let start = index
        while index < end, text.character(at: index) == unit { index += 1 }
        let count = index - start
        guard count >= 3 else { return width > 0 }
        if width == 0 {
            marker = unit
            width = count
        } else if marker == unit && count >= width {
            width = 0
        }
        return false
    }
}
