import Testing

@testable import SwiftMarkdown

private func slice(_ value: String) -> ArraySlice<UInt8> {
  Array(("offset:" + value).utf8).dropFirst(7)
}

@Test func delimiterSyntax() {
  #expect(
    tableAlignments(slice("| - | :- | :--: | --: |")) == [.unspecified, .left, .center, .right])
  #expect(tableAlignments(slice("-|")) == [.unspecified])
  for line in ["", "|", "---", "|--||-", "--|- x", "--|:", "-:-|"] {
    #expect(tableAlignments(slice(line)) == nil)
  }
  #expect(tableIsSparse(columns: 100, lines: 100, bytes: 500))
  #expect(!tableIsSparse(columns: 100, lines: 100, bytes: 2400))
}

@Test func tableBoundariesBeforeInlineParsing() {
  func cells(_ row: String) -> [String] {
    tableCells(slice(row), columns: 3).map { String(decoding: $0, as: UTF8.self) }
  }
  #expect(cells(#"| 🐯 | a\|b | `c|d` | extra |"#) == ["🐯", #"a\|b"#, "`c|d`"])
  #expect(cells(#"x\\|y"#) == [#"x\\"#, "y", ""])
  #expect(cells("`a|b|c") == ["`a", "b", "c"])
  #expect(cells("|``a`|b``||c|") == ["``a`|b``", "", "c"])
  #expect(cells("[x|y](a|b)|z") == ["[x", "y](a|b)", "z"])
  #expect(cells(#"[abc](a|b "hi|x")|c"#) == [#"[abc](a|b "hi|x")"#, "c", ""])
  let ticks = String(repeating: "`", count: 33)
  #expect(cells(ticks + "x|y" + ticks) == [ticks + "x", "y" + ticks, ""])
  #expect(cells("<http://a|b>|z") == ["<http://a|b>", "z", ""])
}
