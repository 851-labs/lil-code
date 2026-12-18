import Foundation
import MarkdownBlocks
import RuneHighlights
import SwiftMarkdown
import SwiftRune

struct Positioned: Equatable {
    let range: NSRange
    let name: String
}

struct Reply<Document> {
    let doc: Document
    let spans: [Positioned]
}

/// Both pipelines own the document and code captures ready for display. The
/// original UTF-16 string is bridged once for fence slicing. No UI or layout.
func referenceReply(_ text: String, _ lexer: RuneHighlighter) throws -> Reply<MarkdownBlocks.MarkdownDocument> {
    let doc = MarkdownBlocks.MarkdownParser.parse(text)
    let value = doc.text as NSString
    var spans = [Positioned]()
    for block in doc.blocks {
        guard case .code(let language?, _) = block.kind else { continue }
        let code = value.substring(with: block.range)
        let captures = try lexer.highlight(code, language: language)
        spans.reserveCapacity(spans.count + captures.count)
        for token in captures {
            let range = NSRange(location: token.range.location + block.range.location, length: token.range.length)
            spans.append(Positioned(range: range, name: token.name))
        }
    }
    return Reply(doc: doc, spans: spans)
}

func swiftReply(_ text: String, _ lexer: SwiftHighlighter) throws -> Reply<SwiftMarkdown.MarkdownDocument> {
    let doc = SwiftMarkdown.MarkdownParser.parse(text)
    let value = doc.text as NSString
    var spans = [Positioned]()
    for block in doc.blocks {
        guard case .code(let language?, _) = block.kind else { continue }
        let code = value.substring(with: block.range)
        let captures = try lexer.highlight(code, language: language)
        spans.reserveCapacity(spans.count + captures.count)
        for token in captures {
            let range = NSRange(location: token.range.location + block.range.location, length: token.range.length)
            spans.append(Positioned(range: range, name: token.name))
        }
    }
    return Reply(doc: doc, spans: spans)
}

/// Force copies of both public fields into a 32-byte record as in RuneToken.
@inline(never)
func materialize(_ text: String, _ language: String, _ lexer: SwiftHighlighter) throws -> [Positioned] {
    try lexer.highlight(text, language: language).map { Positioned(range: $0.range, name: $0.name) }
}
