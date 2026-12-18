import DisplayChecks
import MarkdownBlocks
import SwiftMarkdown
import Testing

private func compare(_ source: String) {
    let reference = MarkdownBlocks.MarkdownParser.parse(source)
    let candidate = SwiftMarkdown.MarkdownParser.parse(source)
    #expect(hasValidRanges(candidate), "Invalid UTF-16 ranges in \(source.debugDescription)")
    #expect(difference(reference, candidate) == nil, "Mismatch for \(source.debugDescription)")
}

@Test func listAndTablePrecedence() {
    let separators = [
        "- |", "- | -", "- | - | -", "-\t|", "- | :--:", "  - | -", "- | --- | ---", "-\t|\t-",
        "-- | --", "-|--", "| - | - |", "-: | -:", "---", "--", "-", "---|",
    ]
    for header in ["A", "A | B", "A | B | C", "🌟"] {
        for separator in separators {
            for row in ["a", "one | two", ""] {
                compare(header + "\n" + separator + "\n" + row)
            }
        }
    }
}

@Test func emptyNestedItemsDoNotStartLazyParagraphs() {
    for outer in ["- ", "* ", "> ", "1. "] {
        for inner in ["-", "*", "1.", "1)", "+"] {
            for padding in ["", " ", "  ", "   ", "\t", "    "] {
                for next in ["a", "🌱", "  child", "\ntext"] {
                    compare(outer + inner + padding + "\n" + next)
                }
            }
        }
    }
}

@Test func multilineCodeAndItsFollowingBreak() {
    let padding = ["", " ", "\t", "\n", "\t\n", " \n", "  \n"]
    for opener in ["Before `", "`", "``"] {
        for leading in padding {
            for contents in ["a", "🍏"] {
                for trailing in padding {
                    for closer in ["`", "``"] {
                        for suffix in ["", "x", " x"] {
                            let span = opener + leading + contents + trailing + closer
                            compare(span + suffix)
                        }
                    }
                }
            }
        }
    }
    for input in ["`\t\n`", "test ``\t \n``", "` x\n`  \nz", "` x\n`\t**y**"] {
        compare(input)
    }
}
