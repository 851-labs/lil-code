import Foundation
import MarkdownBlocks

@testable import LilCodeTranscript

// A separate testable build checks real Markdown snapshots against
// fresh rows and the original Foundation UTF-16 slicing operation.
struct Input: Decodable { let suite, markdown: String }
var prior = MarkdownParser.parse("")
var rows = [TranscriptBlock]()
var cases = 0
var blocks = 0
var kept = 0
var code = 0
var prefixes = 0
var seen = Set<Data>()

@MainActor func check(_ source: String) {
    let doc = MarkdownParser.parse(source)
    let prefix = doc.sharedPrefix(with: prior)
    rows.removeSubrange(prefix.blocks...)
    rows.append(
        contentsOf: TranscriptBlock.markdown(
            "r", document: doc, firstBlock: prefix.blocks,
            firstSpan: prefix.spans))
    let full = TranscriptBlock.markdown("r", document: doc, firstBlock: 0, firstSpan: 0)
    precondition(rows.count == doc.blocks.count && rows == full)
    let text = doc.text as NSString
    for (i, block) in doc.blocks.enumerated() {
        let expected = text.substring(with: block.range)
        let got = rows[i].plain
        precondition(got.utf8.elementsEqual(expected.utf8))
        if case .code = block.kind { code += 1 }
        guard case .text(let body) = rows[i].body else { preconditionFailure() }
        let index = FragmentIndex(body)
        var cursor = 0
        let utf16 = Array(expected.utf16)
        for (j, range) in index.ranges.enumerated() {
            if range.location != cursor {
                precondition(range.location == cursor + 1 && utf16[cursor] == 10)
            }
            precondition(range.upperBound <= utf16.count)
            precondition(!utf16[range.location..<range.upperBound].contains(10))
            if range.location < utf16.count {
                precondition(!(0xdc00...0xdfff).contains(utf16[range.location]))
            }
            precondition(index.page(containing: range.location) == j)
            cursor = range.upperBound
        }
        precondition(cursor == utf16.count)
    }
    cases += 1
    blocks += rows.count
    kept += prefix.blocks
    prior = doc
}
let decoder = JSONDecoder()
while let line = readLine() {
    let item = try decoder.decode(Input.self, from: Data(line.utf8))
    let md = item.markdown
    if item.suite == "cm" || item.suite == "gfm", seen.insert(Data(md.utf8)).inserted {
        for i in md.unicodeScalars.indices.dropFirst() {
            check(String(md.unicodeScalars[..<i]))
            prefixes += 1
        }
    }
    check(md)
}
print("cases=\(cases) growingPrefixes=\(prefixes) checkedBlocks=\(blocks) codeBlocks=\(code) reusedBlocks=\(kept)")
