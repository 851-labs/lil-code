import Foundation
import Testing

@testable import LilCodeTranscript

@Test func prefixLookupUsesHalfOpenRanges() {
    var index = HeightIndex([0, 12, 16, 0, 8])
    #expect(index.index(at: 0) == 1 && index.index(at: 12) == 2)
    #expect(index.index(at: 28) == 4 && index.index(at: 36) == 5)
    index[1] = 20
    #expect(index.offset(2) == 20 && index.total == 44)
    #expect(index.index(at: 43.9) == 4)
    #expect(HeightIndex([]).index(at: 0) == 0)
}

@Test func oneAnchorForHistoryReplyInteractiveToolsAndMedia() throws {
    let layout = TranscriptLayout(expanded: ["outer", "inner"])
    layout.setSize(CGSize(width: 540, height: 200))
    let tools = TranscriptBlock.tool(
        "outer", title: "Read files",
        children: [
            .tool(
                "inner", title: "Read records",
                children: [
                    .image("media", description: "Chart"),
                    .paragraph("log", String(repeating: "line\n", count: 100)),
                ])
        ])
    let attachment = Attachment(kind: "unknown", fallback: "Safe alternative")
    layout.replace(.history, with: [tools, .custom("unknown", attachment: attachment)])
    layout.replace(.reply, with: TranscriptBlock.markdown("r", source: "## Update\n\nText"))
    layout.replace(.continuation, with: (0..<40).map { .paragraph("s\($0)", "Query \($0)") })
    #expect(layout.following && layout.top == layout.limit)
    let unknown = try #require(layout.entry("unknown"))
    #expect(unknown.row.text?.text == "Safe alternative")
    layout.jump(TextPosition("r/0", 0))
    layout.scroll(by: 3)
    let initial = try #require(layout.anchor())
    #expect(initial.position.id == "r/0")
    let image = try #require(layout.entry("media"))
    let y = layout.top
    layout.preservingAnchor { layout.didMeasure(image.row, height: 300) }
    #expect(layout.top == y + 252 && layout.anchor() == initial)
    layout.toggle("outer")
    #expect(layout.entry("log") == nil && layout.entry("inner") == nil)
    #expect(layout.anchor() == initial)
    layout.toggle("outer")
    #expect(layout.entry("log") != nil && layout.anchor() == initial)
    layout.jump(TextPosition("log", 100))
    layout.toggle("inner")
    #expect(layout.anchor()?.position.id == "inner")
    layout.toggle("outer")
    layout.toggle("outer")
    #expect(layout.entry("inner") != nil && layout.entry("log") == nil)
    layout.follow()
    layout.replace(
        .reply,
        with: TranscriptBlock.markdown(
            "r", source: "## Update\n\nAn incomplete span.\n\n" + String(repeating: "a\n\n", count: 200)))
    #expect(layout.top == layout.limit && layout.following)
}

@Test func selectionSurvivesRecyclingAndGrowthOfAnIncompleteFence() throws {
    let layout = TranscriptLayout()
    layout.setSize(CGSize(width: 680, height: 410))
    layout.replace(.history, with: (0..<10000).map { .paragraph("m\($0)", "Item \($0)") })
    let lines = (0..<10000).map { "let value\($0) = \($0)" }
    let text = lines.joined(separator: "\n")
    let open = "## Example\n\n~~~swift\n" + text
    layout.replace(.reply, with: TranscriptBlock.markdown("live", source: open))
    let row = try #require(layout.entry("live/1")?.row)
    let fragments = try #require(row.fragments)
    #expect(fragments.ranges.count == 10000 && layout.count == 10002)
    let start = fragments.ranges[5000].location
    layout.jump(TextPosition("live/1", start))
    let selection = TranscriptSelection(
        TextPosition("live/1", NSMaxRange(fragments.ranges[5030])), TextPosition("live/1", start))
    let expected = lines[5000...5030].joined(separator: "\n")
    #expect(layout.copy(selection) == expected)
    let fixed = layout.anchor()
    #expect(fixed?.position.offset == start)
    layout.replace(.reply, with: TranscriptBlock.markdown("live", source: open + "\n~~~\n\nNext paragraph"))
    #expect(layout.anchor() == fixed && layout.copy(selection) == expected)
    layout.jump(TextPosition("m0", 0))
    #expect(layout.copy(selection) == expected)
    layout.follow()
    #expect(layout.copy(selection) == expected && layout.top == layout.limit)
    let across = TranscriptSelection(TextPosition("m9999", 5), TextPosition("live/1", 3))
    #expect(layout.copy(across) == "9999\nExample\nlet")
}

@Test func revisionsUseExactUnicodeOffsets() throws {
    let layout = TranscriptLayout()
    layout.replace(.reply, with: [.paragraph("r", "é")])
    layout.replace(.reply, with: [.paragraph("r", "e\u{301}")])
    let entry = try #require(layout.entry("r"))
    #expect(entry.row.fragments?.ranges.first?.length == 2)
}

@Test func longParagraphPagesRespectUTF16Clusters() throws {
    let string = String(repeating: "👨‍👨‍👧‍👦日本語e\u{301}", count: 300)
    let body = TextBody(text: string)
    let pages = FragmentIndex(body)
    let source = string as NSString
    #expect(pages.ranges.count > 5)
    #expect(pages.ranges.map { source.substring(with: $0) }.joined() == string)
    let layout = TranscriptLayout()
    layout.replace(.history, with: [.paragraph("text", string)])
    let range = TranscriptSelection(TextPosition("text", 1), TextPosition("text", 2))
    #expect(layout.copy(range) == "👨‍👨‍👧‍👦")
}
