import DisplayChecks
import MarkdownBlocks
import SwiftMarkdown
import Testing

private func compareBlocks(_ source: String) {
    let reference = MarkdownBlocks.MarkdownParser.parse(source)
    let candidate = SwiftMarkdown.MarkdownParser.parse(source)
    #expect(hasValidRanges(candidate), "Invalid UTF-16 ranges in \(source.debugDescription)")
    #expect(difference(reference, candidate) == nil, "Mismatch for \(source.debugDescription)")
}

@Test func interruptedFences() {
    for outer in ["- ", "> ", "1. "] {
        for opener in ["```", "~~~", "````"] {
            for attempt in ["`", "```", "````", "~", "~~~", "~~~~"] {
                for suffix in ["", "text", " # heading", "# heading", " - item", "> test"] {
                    compareBlocks(outer + opener + "\n" + attempt + suffix)
                }
            }
        }
    }
}

@Test func tabStopsInFencedCode() {
    let prefixes = [
        "", " ", "  ", "   ", "    ", "\t", " \t", "  \t", "\t\t", "\t ", " \t\t", "\t  \t",
        "  \t\t", " \t ", "   \t",
    ]
    for outer in ["", "> ", "- ", "1. "] {
        let next = outer == "> " ? outer : String(repeating: " ", count: outer.count)
        for indent in ["", " ", "  ", "   "] {
            for fence in ["```", "~~~python"] {
                let first = outer + indent + fence + "\n"
                let last = "\n" + next + indent + fence.prefix(3)
                for prefix in prefixes {
                    compareBlocks(first + next + prefix + "x" + last)
                }
            }
        }
    }
}

@Test func firstAndFollowingQuoteLines() {
    for intro in ["", "> a\n", ">\n", "> a\n>\n", "a\n", "> - text\n"] {
        for opener in [">", "> ", ">  ", ">   ", ">    ", ">     "] {
            for line in ["> x", ">   x", ">     x", "> \tx", "> \t\tx"] {
                compareBlocks(intro + opener + "```\n" + line + "\n> ```")
            }
        }
    }
}

@Test func isolatedQuotesUpToConfiguredDepth() {
    for marker in ["> ", ">", ">   ", ">\t", "  > "] {
        for depth in [1, 2, 4, 8, 32, 64] {
            let prefix = String(repeating: marker, count: depth)
            let contents = [
                "word", "*leaf*", "🌏", "[x](/link)", "## A", "```js", "", "a b  ", "**a!**", "- word",
            ]
            for text in contents where text != "- word" || depth < 64 {
                for ending in ["", "\n", "\n\nafter"] {
                    compareBlocks(prefix + text + ending)
                }
            }
        }
    }
    let tooDeep = String(repeating: "> ", count: 65) + "**leaf**"
    let doc = SwiftMarkdown.MarkdownParser.parse(tooDeep)
    #expect(doc.text == tooDeep)
    #expect(doc.inlines.isEmpty)
    #expect(hasValidRanges(doc))
}
