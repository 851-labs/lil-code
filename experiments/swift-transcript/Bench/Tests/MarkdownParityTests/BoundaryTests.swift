import DisplayChecks
import MarkdownBlocks
import SwiftMarkdown
import Testing

// Each pair reduces one seeded failure to the boundary under investigation.
// Keep the reference assertion and the nearby passing control outside the
// known issue so an unexpected change or invalid UTF-16 range always fails.
private struct Boundary: Sendable, CustomTestStringConvertible {
    let id: String
    let input: String
    let expectedText: String
    let control: String

    var testDescription: String { id }

    init(_ id: String, _ input: String, _ expectedText: String, control: String) {
        self.id = id
        self.input = input
        self.expectedText = expectedText
        self.control = control
    }
}

private let resolved = [
    Boundary("851/120", "* -  \ntext", "\n\ntext", control: "* -\ntext"),
    Boundary("851/3245", "Heading\n- |\ntext", "Heading\n| text", control: "Heading\n|-|\ntext"),
]

private let outstanding = [
    Boundary("100/17", "https://example.net#_@_", "https://example.net#@",
             control: "https://example.net#section _@_"),
    Boundary("100/1979", "_www.example.org#\\`", "_www.example.org#`",
             control: "www.example.org# \\`"),
    Boundary("100/3193", "* ```\n```new", "\n```new",
             control: "* ```\n  ```\n```new"),
    Boundary("100/3416", "**a www.example.org#**-", "a www.example.org#-",
             control: "**a www.example.org#** -"),
    Boundary("851/32", "[a](~~`)`~~", "[a]()",
             control: "[a](url) ~~`)`~~"),
    Boundary("851/233", "_see https://example.net_(", "see https://example.net(",
             control: "_see https://example.net_ ("),
    Boundary("851/1586", "` x\n`y", "x y", control: "`x\n`y"),
    Boundary("851/2269", "`\t\nx `", "x", control: "`\nx `"),
    Boundary("851/2600", "1. ```\n`# Title", "\nTitle", control: "1. ```\n   ```\n# Title"),
    Boundary("851/4809", "https://example.net#__[__", "https://example.net#[",
             control: "https://example.net# __[__"),
]

@Test(arguments: outstanding + resolved)
private func nearbyControl(_ sample: Boundary) {
    let reference = MarkdownBlocks.MarkdownParser.parse(sample.control)
    let candidate = SwiftMarkdown.MarkdownParser.parse(sample.control)
    #expect(hasValidRanges(candidate))
    #expect(difference(reference, candidate) == nil)
}

@Test(arguments: resolved)
private func resolvedInput(_ sample: Boundary) {
    let reference = MarkdownBlocks.MarkdownParser.parse(sample.input)
    let candidate = SwiftMarkdown.MarkdownParser.parse(sample.input)
    #expect(reference.text.utf8.elementsEqual(sample.expectedText.utf8))
    #expect(hasValidRanges(candidate))
    #expect(difference(reference, candidate) == nil)
}

@Test(arguments: outstanding)
private func reducedInput(_ sample: Boundary) {
    let reference = MarkdownBlocks.MarkdownParser.parse(sample.input)
    let candidate = SwiftMarkdown.MarkdownParser.parse(sample.input)
    #expect(reference.text.utf8.elementsEqual(sample.expectedText.utf8))
    #expect(hasValidRanges(candidate))
    withKnownIssue("Documented display difference in the frozen Swift experiment") {
        #expect(difference(reference, candidate) == nil)
    }
}
