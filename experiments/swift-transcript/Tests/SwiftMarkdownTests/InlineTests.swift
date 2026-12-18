import Foundation
import Testing
import SwiftMarkdown

@Test func delimiterSplitsAndNestedUnicode() {
    let document = MarkdownParser.parse("A ***😀*** **a *b*** ***c** d* foo_bar_baz")
    #expect(document.text == "A 😀 a b c d foo_bar_baz")
    #expect(document.inlines.map(\.kind) == [
        .emphasis, .strong, .strong, .emphasis, .emphasis, .strong
    ])
    #expect(document.inlines.map(\.range) == [
        NSRange(location: 2, length: 2), NSRange(location: 2, length: 2),
        NSRange(location: 5, length: 3), NSRange(location: 7, length: 1),
        NSRange(location: 9, length: 3), NSRange(location: 9, length: 1)
    ])
}

@Test func codeAndBreaks() {
    let document = MarkdownParser.parse("x \\* `` `a\nb` ``  \n~~z~~\n` `")
    #expect(document.text == "x * `a b`\nz  ")
    #expect(document.inlines.map(\.kind) == [.code, .strikethrough, .code])
}

@Test func explicitLinkScopes() {
    let document = MarkdownParser.parse("*[a **b**](u)* [*x](v) y*")
    #expect(document.text == "a b *x y*")
    #expect(document.inlines.map(\.kind) == [
        .emphasis, .link(destination: "u"), .strong, .link(destination: "v")
    ])
}
