import Foundation

private typealias Line = ArraySlice<UInt8>

public enum MarkdownParser {
  public static func parse(_ source: String) -> MarkdownDocument {
    let size = source.utf8.count
    if size > 0 && size <= 16 * 1024 * 1024 {
      var parser = Blocks()
      let bytes = Array(source.utf8)
      if size >= 64, let prose = simpleParagraphs(bytes) { return prose }
      var lines: [Line] = []
      lines.reserveCapacity(min(8192, size / 36))
      var canonical = true
      var start = 0
      while start < size {
        var end = start
        while end < size && bytes[end] != 10 && bytes[end] != 13 { end += 1 }
        lines.append(bytes[start..<end])
        if end < size && bytes[end] == 13 { canonical = false }
        start = end + 1
        if start < size && bytes[end] == 13 && bytes[start] == 10 { start += 1 }
        if lines.count > 1_048_576 { return plain(source) }
      }
      parser.pending.reserveCapacity(min(8192, lines.count / 2))
      parser.read(lines, at: Context(), original: canonical ? bytes[...] : nil)
      if let document = parser.render(size) { return document }
    }
    return plain(source)
  }

  // Fast path for ordinary ASCII prose. Any potential Markdown syntax or
  // indentation sends the entire input through normal block processing.
  private static let special: [Bool] = {
    var table = Array(repeating: false, count: 256)
    for i in 0..<32 where i != 10 { table[i] = true }
    for i in 127..<256 { table[i] = true }
    for c in "*_~`[<\\@&".utf8 { table[Int(c)] = true }
    return table
  }()

  private static func simpleParagraphs(_ bytes: [UInt8]) -> MarkdownDocument? {
    guard let first = bytes.first, (65...90).contains(first) || (97...122).contains(first) else {
      return nil
    }
    let flags = special
    var blocks: [MarkdownBlock] = []
    var text = bytes
    var start = 0
    var end = 0
    var i = 0
    var lines = 0
    while i < bytes.count {
      let c = bytes[i]
      if flags[Int(c)] { return nil }
      if c == 10 {
        if bytes[i - 1] == 32 { return nil }
        lines += 1
        if lines >= 524_288 { return nil }
        if i + 1 < bytes.count && bytes[i + 1] != 10 {
          let next = bytes[i + 1]
          guard (65...90).contains(next) || (97...122).contains(next) else { return nil }
          if end > start {
            text[end] = 32
            end += 1
          }
        } else if end > start {
          blocks.append(
            MarkdownBlock(
              kind: .paragraph, range: NSRange(location: start, length: end - start),
              quoteDepth: 0, listDepth: 0, listMarker: nil, taskChecked: nil))
          if blocks.count >= 262_144 { return nil }
          text[end] = 10
          end += 1
          start = end
        }
      } else {
        if i + 2 < bytes.count
          && ((c == 104 && bytes[i + 1] == 116 && bytes[i + 2] == 116)
            || (c == 102 && bytes[i + 1] == 116 && bytes[i + 2] == 112)
            || (c == 119 && bytes[i + 1] == 119 && bytes[i + 2] == 119))
        {
          return nil
        }
        text[end] = c
        end += 1
      }
      i += 1
    }
    guard bytes.last != 32 else { return nil }
    if end > start {
      blocks.append(
        MarkdownBlock(
          kind: .paragraph, range: NSRange(location: start, length: end - start),
          quoteDepth: 0, listDepth: 0, listMarker: nil, taskChecked: nil))
    } else if end > 0 {
      end -= 1
    }
    return MarkdownDocument(
      text: String(decoding: text[..<end], as: UTF8.self), blocks: blocks, inlines: [])
  }

  private static func plain(_ source: String) -> MarkdownDocument {
    let block = MarkdownBlock(
      kind: .paragraph, range: NSRange(location: 0, length: source.utf16.count),
      quoteDepth: 0, listDepth: 0, listMarker: nil, taskChecked: nil)
    return MarkdownDocument(text: source, blocks: source.isEmpty ? [] : [block], inlines: [])
  }
}

struct Output {
  var workspace = InlineWorkspace()
  var text: [UInt8] = []
  var offset = 0
  var inlines: [MarkdownInline] = []
  var nodesRemaining = 262_144
  var linkBytesRemaining = 16 * 1024 * 1024

  mutating func append(_ bytes: ArraySlice<UInt8>) {
    guard !bytes.isEmpty else { return }
    text.append(contentsOf: bytes)
    // Each scalar lead counts once, or twice for a four-byte UTF-8 sequence.
    // All source slices begin and end at scalar boundaries.
    var count = bytes.count
    for byte in bytes where byte >= 128 {
      if byte < 192 { count -= 1 } else if byte >= 240 { count += 1 }
    }
    offset += count
  }
  mutating func append(_ value: String) {
    text.append(contentsOf: value.utf8)
    offset += value.utf16.count
  }
}

private func blank(_ c: UInt8) -> Bool { c == 32 || c == 9 }
extension ArraySlice where Element == UInt8 {
  fileprivate var simple: Bool {
    guard let c = first else { return false }
    return (65...90).contains(c) || (97...122).contains(c)
  }
  fileprivate var left: Self { drop(while: blank) }
  fileprivate var right: Self {
    var end = endIndex
    while end > startIndex && blank(self[end - 1]) { end -= 1 }
    return self[..<end]
  }
  fileprivate var indent: Int { indentation(from: 0) }
  fileprivate func indentation(from base: Int) -> Int {
    var n = 0
    for c in self {
      if c == 32 { n += 1 } else if c == 9 { n += 4 - (base + n) % 4 } else { break }
    }
    return n
  }
  fileprivate func strip(_ columns: Int, from base: Int = 0, verbatim: Bool = false) -> Self {
    var n = 0
    var i = startIndex
    while i < endIndex && n < columns && blank(self[i]) {
      n += self[i] == 9 ? 4 - (base + n) % 4 : 1
      i += 1
    }
    // Code preserves every unconsumed tab. A tab split by the indentation
    // boundary contributes only its remaining spaces.
    if verbatim {
      if n <= columns { return self[i...] }
      return (Array(repeating: 32, count: n - columns) + self[i...])[...]
    }
    if n > columns || ((base + columns) % 4 != 0 && i < endIndex && blank(self[i])) {
      while i < endIndex && blank(self[i]) {
        n += self[i] == 9 ? 4 - (base + n) % 4 : 1
        i += 1
      }
      return (Array(repeating: 32, count: n - columns) + self[i...])[...]
    }
    return self[i...]
  }
  fileprivate var quoted: Self? { quoted(from: 0) }
  fileprivate func quoted(from base: Int, verbatim: Bool = false) -> Self? {
    guard indent < 4, left.first == 62 else { return nil }
    return left.dropFirst().strip(1, from: base + indent + 1, verbatim: verbatim)
  }
  fileprivate var rule: Bool {
    guard let c = first, c == 45 || c == 42 || c == 95 else { return false }
    var count = 0
    for b in self {
      if b == c { count += 1 } else if !blank(b) { return false }
    }
    return count >= 3
  }
  fileprivate var heading: (Int, Self)? {
    guard first == 35 else { return nil }
    let tail = drop(while: { $0 == 35 })
    let level = count - tail.count
    guard level <= 6, tail.isEmpty || blank(tail.first!) else { return nil }
    let value = tail.right
    var end = value.endIndex
    while end > value.startIndex && value[end - 1] == 35 { end -= 1 }
    if end > value.startIndex && blank(value[end - 1]) { return (level, value[..<end].left.right) }
    return (level, value.left)
  }
  fileprivate var fence: (UInt8, Int, Self)? {
    guard let c = first, c == 96 || c == 126 else { return nil }
    let tail = drop(while: { $0 == c })
    guard count - tail.count >= 3, c != 96 || !tail.contains(c) else { return nil }
    var info = tail.drop(while: { $0 == 32 })
    while info.last == 32 { info = info.dropLast() }
    return (c, count - tail.count, info)
  }
  fileprivate var item: (delimiter: UInt8, number: Int?, width: Int, content: Self)? {
    item(from: 0)
  }
  fileprivate func item(from base: Int) -> (
    delimiter: UInt8, number: Int?, width: Int, content: Self
  )? {
    let spaces = indent
    guard spaces < 4 else { return nil }
    let value = left
    guard let c = value.first else { return nil }
    var n: Int?
    var rest = value
    if c >= 48 && c <= 57 {
      var k = 0
      while let d = rest.first, d >= 48 && d <= 57 {
        if value.count - rest.count >= 9 { return nil }
        k = k * 10 + Int(d - 48)
        rest = rest.dropFirst()
      }
      guard rest.first == 46 || rest.first == 41 else { return nil }
      n = k
    } else if c != 45 && c != 43 && c != 42 {
      return nil
    }
    let delimiter = rest.first!
    let width = spaces + value.count - rest.count + 1
    rest = rest.dropFirst()
    guard rest.isEmpty || blank(rest.first!) else { return nil }
    let padding = rest.indentation(from: base + width)
    let extra = padding > 4 || rest.left.isEmpty ? 1 : padding
    return (delimiter, n, width + extra, rest.strip(extra, from: base + width))
  }
  fileprivate var interrupts: Bool {
    guard indent < 4 else { return false }
    let s = left
    if s.first == 62 || s.rule || s.heading != nil || s.fence != nil { return true }
    if let m = item {
      return (m.number ?? 1) == 1 && (!m.content.isEmpty || last.map(blank) == true)
    }
    return false
  }
}

private struct Context {
  var column = 0
  var quote = 0, list = 0
  var marker: String?
  var checked: Bool?
}

private struct Leaf {
  let kind: MarkdownBlock.Kind
  let context: Context
  let bytes: Line
  let columns: [MarkdownCell.Alignment]
}

// Lazy continuation applies to paragraphs, never to a fenced code block.
// Track the fence as container markers are removed, before parsing children.
private struct ContainerFence {
  var marker: UInt8?
  var length = 0

  mutating func observe(_ line: Line) {
    guard line.indent < 4 else { return }
    let trimmed = line.left
    if let marker {
      guard trimmed.first == marker else { return }
      let rest = trimmed.drop(while: { $0 == marker })
      if trimmed.count - rest.count >= length && rest.left.isEmpty { self.marker = nil }
    } else {
      var inner = trimmed
      for _ in 0...64 {
        if let (c, n, _) = inner.fence {
          marker = c
          length = n
          return
        }
        if let quote = inner.quoted {
          inner = quote
        } else if let item = inner.item {
          inner = item.content
        } else {
          return
        }
        if inner.indent >= 4 { return }
        inner = inner.left
      }
    }
  }

  // When a line leaves a container, MD4C tries to close any open
  // fence first. Even a failed attempt advances the recognition cursor.
  // The paragraph still sees the full line if no new block starts.
  func resume(_ lines: inout [Line], at index: inout Int, paragraph: inout Int?) {
    let line = lines[index]
    guard let marker, line.indent < 4, line.left.first == marker else { return }
    let start = line.left
    var rest = start.drop(while: { $0 == marker })
    if start.count - rest.count >= length { rest = rest.left }
    if rest.left.isEmpty {
      index += 1
    } else if let first = rest.first, !blank(first),
      first == 62 || rest.item != nil || rest.heading != nil || rest.rule
    {
      lines[index] = rest
    } else {
      paragraph = index
    }
  }
}

private struct Blocks {
  var pending: [Leaf] = []
  var refs: [String: String] = [:]
  var budget = 262_144

  mutating func emit(
    _ kind: MarkdownBlock.Kind, _ bytes: Line, _ context: inout Context,
    _ columns: [MarkdownCell.Alignment] = []
  ) {
    budget -= 1 + columns.count
    pending.append(Leaf(kind: kind, context: context, bytes: bytes, columns: columns))
    context.marker = nil
    context.checked = nil
  }

  func render(_ size: Int) -> MarkdownDocument? {
    guard budget >= 0 else { return nil }
    var output = Output(nodesRemaining: budget)
    output.text.reserveCapacity(size)
    output.inlines.reserveCapacity(pending.count)
    var blocks: [MarkdownBlock] = []
    var parts: [Line] = []
    blocks.reserveCapacity(pending.count)
    for leaf in pending {
      if !blocks.isEmpty {
        output.text.append(10)
        output.offset += 1
      }
      let start = output.offset
      var kind = leaf.kind
      switch kind {
      case .code:
        if leaf.bytes.contains(0) {
          output.append(
            String(decoding: leaf.bytes, as: UTF8.self).replacingOccurrences(of: "\0", with: "�\0"))
        } else {
          output.append(leaf.bytes)
        }
      case .tableRow(let header, _):
        tableCells(leaf.bytes, columns: leaf.columns.count, into: &parts)
        var cells: [MarkdownCell] = []
        cells.reserveCapacity(parts.count)
        for (index, part) in parts.enumerated() {
          if index > 0 {
            output.text.append(9)
            output.offset += 1
          }
          let pos = output.offset
          output.inline(part, refs: refs)
          cells.append(
            MarkdownCell(
              range: NSRange(location: pos, length: output.offset - pos),
              alignment: leaf.columns[index]))
        }
        kind = .tableRow(header: header, cells: cells)
      default: output.inline(leaf.bytes, refs: refs)
      }
      if output.nodesRemaining < 0 || output.linkBytesRemaining < 0 { return nil }
      let c = leaf.context
      blocks.append(
        MarkdownBlock(
          kind: kind, range: NSRange(location: start, length: output.offset - start),
          quoteDepth: c.quote, listDepth: c.list, listMarker: c.marker, taskChecked: c.checked))
    }
    return MarkdownDocument(
      text: String(decoding: output.text, as: UTF8.self), blocks: blocks, inlines: output.inlines)
  }

  mutating func read(
    _ input: [Line], at initial: Context, lazyLines: Set<Int> = [], original: Line? = nil
  ) {
    var lines = input
    var paragraphAfterFence: Int?
    var context = initial
    guard context.list + context.quote <= 64 else {
      budget = -1
      return
    }
    var i = 0
    while i < lines.count && budget >= 0 {
      let line = lines[i]
      if line.isEmpty {
        i += 1
        continue
      }
      var value = line.left
      if value.isEmpty {
        i += 1
        continue
      }
      let spaces = line.indent
      if spaces >= 4 {
        var body: [Line] = []
        while i < lines.count && (lines[i].indent >= 4 || lines[i].left.isEmpty) {
          body.append(lines[i].strip(4))
          i += 1
        }
        while body.last?.left.isEmpty == true { body.removeLast() }
        emit(.code(language: nil, info: ""), join(body), &context)
      } else if i != paragraphAfterFence, let (c, length, metadata) = value.fence {
        let info = attribute(metadata)
        let lang = attribute(metadata.prefix(while: { !blank($0) }))
        i += 1
        let start = i
        while i < lines.count {
          let part = lines[i]
          if part.first == c || (part.first == 32 && part.indent < 4 && part.left.first == c) {
            let tail = part.left.drop(while: { $0 == c })
            if part.left.count - tail.count >= length && tail.left.isEmpty { break }
          }
          i += 1
        }
        let body: Line
        if let original, spaces == 0, start < i {
          // Top-level LF fences preserve a contiguous source slice, including internal newlines.
          body = original[lines[start].startIndex..<lines[i - 1].endIndex]
        } else {
          body = join(lines[start..<i].map { $0.strip(spaces, from: context.column, verbatim: true) })
        }
        if i < lines.count { i += 1 }
        emit(.code(language: lang.isEmpty ? nil : lang, info: info), body, &context)
      } else if let (level, text) = value.heading {
        emit(.heading(level: level), text, &context)
        i += 1
      } else if value.rule {
        emit(.thematicBreak, [], &context)
        i += 1
      } else if value.first == 62 {
        if i + 1 == lines.count || lines[i + 1].isEmpty {
          // An isolated line cannot have a lazy continuation. Peel its quote
          // markers once, avoiding nested line arrays and repeated fence scans.
          var nested = line
          var inner = context
          while let quoted = nested.quoted(from: inner.column) {
            inner.quote += 1
            if inner.quote + inner.list > 64 {
              budget = -1
              return
            }
            inner.column += nested.indent + 2
            nested = quoted.indent < 4 ? quoted.left : quoted
          }
          let before = pending.count
          if nested.simple {
            emit(.paragraph, nested.right, &inner)
          } else {
            read([nested], at: inner)
          }
          if before != pending.count {
            context.marker = nil
            context.checked = nil
          }
          i += 1
          continue
        }
        var body: [Line] = []
        var fence = ContainerFence()
        var lazyRows: Set<Int> = []
        while i < lines.count {
          if let strip = lines[i].quoted(from: context.column, verbatim: fence.marker != nil) {
            // A new container takes up to four columns of padding. Later
            // lines consume just the optional first space after the marker.
            let quoted = body.isEmpty && strip.indent < 4 ? strip.left : strip
            if lazyLines.contains(i) { lazyRows.insert(body.count) }
            fence.observe(quoted)
            body.append(quoted)
          } else if fence.marker != nil {
            fence.resume(&lines, at: &i, paragraph: &paragraphAfterFence)
            break
          } else if lines[i].item == nil && lazy(lines[i], after: body.last) {
            lazyRows.insert(body.count)
            body.append(lines[i])
          } else {
            break
          }
          i += 1
        }
        var inner = context
        inner.quote += 1
        inner.column += spaces + 2
        let before = pending.count
        read(body, at: inner, lazyLines: lazyRows)
        if before != pending.count {
          context.marker = nil
          context.checked = nil
        }
      } else if let first = line.item {
        if context.marker != nil { emit(.paragraph, [], &context) }
        var ordinal = first.number
        while i < lines.count, budget >= 0, let m = lines[i].item(from: context.column),
          m.delimiter == first.delimiter, !lines[i].left.rule
        {
          var inner = context
          inner.list += 1
          inner.column += m.width
          if let n = ordinal {
            inner.marker = String(n) + String(Unicode.Scalar(m.delimiter))
            ordinal = n + 1
          } else {
            inner.marker = "•"
          }
          var content = m.content
          if content.count >= 3, content.first == 91, content[content.startIndex + 2] == 93,
            content.count == 3 || blank(content[content.startIndex + 3])
          {
            let box = content[content.startIndex + 1]
            if box == 32 || box == 88 || box == 120 {
              inner.checked = box != 32
              content = content.dropFirst(3).left
            }
          }
          if content.simple,
            i + 1 == lines.count || (lines[i + 1].indent < m.width && lines[i + 1].item != nil)
              || (lines[i + 1].isEmpty
                && (i + 2 == lines.count
                  || lines[i + 2].indent < m.width && !lines[i + 2].left.isEmpty))
          {
            if inner.quote + inner.list > 64 {
              budget = -1
              return
            }
            emit(.paragraph, content.right, &inner)
            i += 1
            if i < lines.count && lines[i].isEmpty { i += 1 }
            continue
          }
          // MD4C identifies task syntax only after classifying the line
          // as paragraph text. Keep the marker for block recognition and
          // lazy continuation, then remove it before inline processing.
          var body = [m.content]
          var fence = ContainerFence()
          fence.observe(m.content)
          var lazyRows: Set<Int> = []
          i += 1
          while i < lines.count {
            let next = lines[i]
            if next.left.isEmpty {
              if body.count == 1 && body[0].left.isEmpty { break }
              body.append(next.indent >= m.width ? next.strip(m.width) : next)
            } else if next.indent >= m.width {
              if lazyLines.contains(i) { lazyRows.insert(body.count) }
              let part = next.strip(m.width, from: context.column, verbatim: fence.marker != nil)
              fence.observe(part)
              body.append(part)
            } else if fence.marker != nil {
              fence.resume(&lines, at: &i, paragraph: &paragraphAfterFence)
              break
            } else if next.item == nil && lazy(next, after: body.last) {
              lazyRows.insert(body.count)
              body.append(next)
            } else {
              break
            }
            i += 1
          }
          let before = pending.count
          read(body, at: inner, lazyLines: lazyRows)
          if before == pending.count { emit(.paragraph, [], &inner) }
        }
      } else {
        if i == 0 && context.checked != nil { value = value.dropFirst(3).left }
        if i + 1 == lines.count || lines[i + 1].isEmpty {
          let single = value.right
          if single.first != 91 {
            emit(.paragraph, single, &context)
            i += 1
            continue
          }
        }
        var parts = [value]
        var level: Int?
        i += 1
        var columns: [MarkdownCell.Alignment]?
        while i < lines.count {
          let next = lines[i]
          let trimmed = next.left.right
          guard let c = trimmed.first else { break }
          if next.indent < 4 && !lazyLines.contains(i) {
            if (c == 45 || c == 61) && trimmed.allSatisfy({ $0 == c }) {
              level = c == 45 ? 2 : 1
              i += 1
              break
            }
            // Container openers take precedence over table delimiters.
            // Setext underlines have already been handled above.
            if next.interrupts { break }
            if parts.count == 1 && (c == 124 || c == 58 || c == 45),
              let alignments = tableAlignments(trimmed)
            {
              columns = alignments
              i += 1
              break
            }
          }
          parts.append(next.left)
          i += 1
        }
        if let columns {
          let start = i
          var bytes = value.right.count + lines[i - 1].left.right.count
          while i < lines.count {
            let row = lines[i]
            let trimmed = row.left
            if trimmed.isEmpty
              || row.indent < 4 && (trimmed.rule || row.item != nil || trimmed.first == 62)
            {
              break
            }
            bytes += trimmed.right.count
            i += 1
          }
          if !tableIsSparse(columns: columns.count, lines: i - start + 2, bytes: bytes) {
            emit(.tableRow(header: true, cells: []), value.right, &context, columns)
            for row in lines[start..<i] where budget >= 0 {
              emit(.tableRow(header: false, cells: []), row.left.right, &context, columns)
            }
            continue
          }
          parts.append(contentsOf: lines[(start - 1)..<i].map { $0.left })
        }
        var paragraph = join(parts).right
        while paragraph.first == 91, let ref = definition(paragraph), ref.end > paragraph.startIndex
        {
          if refs[ref.key] == nil { refs[ref.key] = ref.destination }
          paragraph = paragraph[ref.end...].dropFirst()
        }
        if !paragraph.isEmpty || (value.isEmpty && level != nil && context.checked != nil) {
          emit(level.map { .heading(level: $0) } ?? .paragraph, paragraph, &context)
        } else if level != nil {
          i -= 1
        }
      }
    }
  }

  private func lazy(_ next: Line, after previous: Line?) -> Bool {
    guard let previous, !previous.left.isEmpty, previous.indent < 4, !next.left.isEmpty,
      !next.interrupts
    else { return false }
    // A lazy continuation can extend only the innermost paragraph.
    var p = previous.left
    for _ in 0...64 {
      if p.isEmpty || p.heading != nil || p.fence != nil || p.rule { return false }
      if let item = p.item {
        // Residual list padding is not paragraph text.
        guard item.content.indent < 4 else { return false }
        p = item.content.left
      } else if let quote = p.quoted {
        if quote.indent >= 4 { return false }
        p = quote.left
      } else {
        return p.indent < 4
      }
    }
    return false
  }

  private func join(_ lines: [Line]) -> Line {
    guard let first = lines.first else { return [] }
    if lines.count == 1 { return first }
    var result: [UInt8] = []
    result.reserveCapacity(lines.reduce(lines.count - 1) { $0 + $1.count })
    result.append(contentsOf: first)
    for line in lines.dropFirst() {
      result.append(10)
      result.append(contentsOf: line)
    }
    return result[...]
  }
}
