import Foundation
import SwiftMarkdown
import Testing

@Test func linkTailAndMailBoundaries() {
  let doc = MarkdownParser.parse("www.example.org/q?x=1&ab; a.b+c@d.org. a.b+c_e@d.org_")
  #expect(
    doc.inlines.map(\.kind) == [
      .link(destination: "http://www.example.org/q?x=1"),
      .link(destination: "mailto:a.b+c@d.org"),
    ])
  #expect(
    doc.inlines.map { (doc.text as NSString).substring(with: $0.range) } == [
      "www.example.org/q?x=1", "a.b+c@d.org",
    ])
}

@Test func linksUseDecodedAttributesAndUTF16Offsets() {
  let doc = MarkdownParser.parse(
    "🌊 [a](a(b)\\)&amp;b 'title') [🌱][two words]\n\n[TWO   words]: <a b> \"title\"")
  #expect(doc.text == "🌊 a 🌱")
  #expect(doc.inlines.map(\.kind) == [.link(destination: "a(b))&b"), .link(destination: "a b")])
  #expect(
    doc.inlines.map(\.range) == [NSRange(location: 3, length: 1), NSRange(location: 5, length: 2)])
}
