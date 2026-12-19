import Foundation
import MarkdownBlocks
import Testing

@Test func sharedPrefixStopsBeforeChangedFormatting() {
    let lead = "**α🌳**\n\n"
    let original = MarkdownParser.parse(lead + "[guide][ref]\n\n[ref]: https://example.org/a")
    for change in [
        "guide", "**guide**", "[guide][ref]\n\n[ref]: https://example.org/b", "## guide",
    ] {
        let revised = MarkdownParser.parse(lead + change)
        #expect(revised.text == original.text)
        let common = revised.sharedPrefix(with: original)
        #expect(common.blocks == 1 && common.spans == 1)
        #expect(original.sharedPrefix(with: revised).blocks == 1)
    }
    let longer = MarkdownParser.parse(
        lead + "[guide][ref]\n\n~~~swift\nlet n = 1\n~~~\n\n[ref]: https://example.org/a")
    let common = longer.sharedPrefix(with: original)
    #expect(common.blocks == 2 && common.spans == 2)
}

@Test func sharedPrefixComparesExactUnicodeIncludingMetadata() {
    // Both spellings look alike and use the same number of UTF-16 units.
    for source in ["Å", "[name](document:Å)", "~~~Å\nx\n~~~"] {
        let first = MarkdownParser.parse(source)
        let second = MarkdownParser.parse(source.replacingOccurrences(of: "Å", with: "\u{212B}"))
        #expect(first == second)
        #expect(first.sharedPrefix(with: second).blocks == 0)
    }
    let old = MarkdownParser.parse("🌅\n\nα")
    let new = MarkdownParser.parse("🌅\n\nβ")
    #expect(new.sharedPrefix(with: old).blocks == 1)
}
