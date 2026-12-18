import DisplayChecks
import MarkdownBlocks
import SwiftMarkdown
import Testing

private func compareLinks(_ source: String) {
    let reference = MarkdownBlocks.MarkdownParser.parse(source)
    let candidate = SwiftMarkdown.MarkdownParser.parse(source)
    #expect(hasValidRanges(candidate), "Invalid UTF-16 ranges in \(source.debugDescription)")
    #expect(difference(reference, candidate) == nil, "Mismatch for \(source.debugDescription)")
}

@Test func emphasisAndURLPunctuation() {
    let addresses = [
        "www.example.org", "https://example.net", "https://example.org#",
        "https://example.org/", "https://example.org/a?x=",
    ]
    for before in ["", "**see ", "_see ", "~~see ", "see "] {
        for address in addresses {
            for markup in ["**", "_", "~~", "_x_", "_?_", "__!__", "__x__", "\\`"] {
                for after in ["", "-", "(", ")", " and more", "."] {
                    compareLinks(before + address + markup + after)
                }
            }
        }
    }
}

@Test func linkDestinationCannotEndInsideCode() {
    for label in ["[a]", "![a]", "[**x**]", "[🌏]"] {
        for leading in ["", "/path/", "~~", "\\", "\\\\"] {
            for opener in ["`", "``", "```"] {
                for closer in ["`", "``", "```", ""] {
                    for tail in ["", " more", "~~"] {
                        compareLinks(label + "(" + leading + opener + ")" + closer + tail)
                    }
                }
            }
        }
    }
}

@Test func autolinkRequiresARealBoundary() {
    for source in [
        "**see a@example.org**", "a@example.org**b**", "[www.site.org#]](/dest)",
        "www.site.org`x`", "www.site.org[a](b)", "[https://example.net/x&amp;y](/outer)",
        "[a](`)`\n\n[a]: /shortcut",
    ] {
        compareLinks(source)
    }
    let prefixes = String(repeating: "https://example.org/(", count: 2048)
    for ending in ["\0", "`code`", "[link](url)"] {
        let doc = SwiftMarkdown.MarkdownParser.parse(prefixes + ending)
        #expect(hasValidRanges(doc))
        #expect(doc.inlines.count <= 1)
    }
}
