// Link rules adapted from MD4C by Martin Mitáš. See Markdown.md for MIT notice.
import Foundation

private typealias Bytes = ArraySlice<UInt8>

private func alnum(_ c: UInt8) -> Bool {
  (48...57).contains(c) || (97...122).contains(c | 32)
}

private func punct(_ c: UInt8) -> Bool {
  (33...126).contains(c) && !alnum(c)
}

func entity(_ bytes: ArraySlice<UInt8>, at i: Int) -> (text: String, end: Int)? {
  let from = i + 1
  guard from < bytes.endIndex else { return nil }
  if bytes[from] == 35 {
    var j = from + 1
    let hex = j < bytes.endIndex && bytes[j] | 32 == 120
    if hex { j += 1 }
    let first = j
    var n: UInt32 = 0
    while j < bytes.endIndex && j - first < (hex ? 6 : 7) {
      let c = bytes[j]
      if (48...57).contains(c) {
        n = n * (hex ? 16 : 10) + UInt32(c - 48)
      } else if hex && (97...102).contains(c | 32) {
        n = n * 16 + UInt32((c | 32) - 87)
      } else {
        break
      }
      j += 1
    }
    guard j > first, j < bytes.endIndex, bytes[j] == 59 else { return nil }
    return (n == 0 ? "�" : String(Unicode.Scalar(n) ?? "�"), j + 1)
  }
  guard let end = bytes[from...].prefix(5).firstIndex(of: 59) else { return nil }
  let text: String
  switch String(decoding: bytes[from..<end], as: UTF8.self) {
  case "amp", "AMP": text = "&"
  case "lt", "LT": text = "<"
  case "gt", "GT": text = ">"
  case "quot", "QUOT": text = "\""
  case "apos": text = "'"
  case "nbsp": text = "\u{a0}"
  case "copy", "COPY": text = "©"
  default: return nil
  }
  return (text, end + 1)
}

func attribute(_ bytes: ArraySlice<UInt8>) -> String { decodeAttribute(bytes, escapes: true) }

private func decodeAttribute(_ b: Bytes, escapes: Bool) -> String {
  var start = b.startIndex
  var i = start
  var result = ""
  while i < b.endIndex {
    let replacement: String
    let end: Int
    if b[i] == 92, escapes, i + 1 < b.endIndex, punct(b[i + 1]) {
      replacement = String(Unicode.Scalar(b[i + 1]))
      end = i + 2
    } else if b[i] == 38, let e = entity(b, at: i) {
      (replacement, end) = e
    } else if b[i] == 0 {
      replacement = "�"
      end = i + 1
    } else {
      i += 1
      continue
    }
    result += String(decoding: b[start..<i], as: UTF8.self)
    result += replacement
    start = end
    i = end
  }
  let tail = String(decoding: b[start...], as: UTF8.self)
  return start == b.startIndex ? tail : result + tail
}

private func spaces(_ b: Bytes, _ start: Int, newline: Bool = true) -> Int {
  var i = start
  var allow = newline
  while i < b.endIndex {
    if allow && b[i] == 10 { allow = false } else if b[i] != 32 && b[i] != 9 { break }
    i += 1
  }
  return i
}

private func destination(_ b: Bytes, _ start: Int) -> (Bytes, Int)? {
  guard start < b.endIndex else { return nil }
  let angle = b[start] == 60
  let first = angle ? start + 1 : start
  var i = first
  var level = 0
  while i < b.endIndex {
    let c = b[i]
    if c == 92 && i + 1 < b.endIndex && punct(b[i + 1]) {
      i += 2
      continue
    }
    if angle {
      if c == 60 || c == 10 { return nil }
      if c == 62 { return (b[first..<i], i + 1) }
    } else {
      if c <= 32 || c == 127 { break }
      if c == 40 {
        level += 1
        if level > 32 { return nil }
      }
      if c == 41 {
        if level == 0 { break }
        level -= 1
      }
    }
    i += 1
  }
  return !angle && level == 0 && i > first ? (b[first..<i], i) : nil
}

private func titleEnd(_ b: Bytes, _ start: Int) -> Int? {
  var i = spaces(b, start)
  guard i > start && i < b.endIndex else { return nil }
  let opener = b[i]
  guard opener == 34 || opener == 39 || opener == 40 else { return nil }
  let closer = opener == 40 ? 41 : opener
  i += 1
  while i < b.endIndex {
    if b[i] == closer { return i + 1 }
    if b[i] == 40 && opener == 40 { break }
    if b[i] == 92 && i + 1 < b.endIndex && punct(b[i + 1]) { i += 1 }
    i += 1
  }
  return nil
}

private func key(_ b: Bytes) -> String {
  if b.allSatisfy({ $0 >= 97 && $0 <= 122 || $0 >= 48 && $0 <= 57 || $0 == 45 || $0 == 95 }) {
    return String(decoding: b, as: UTF8.self)
  }
  return String(decoding: b, as: UTF8.self).split(whereSeparator: \.isWhitespace)
    .joined(separator: " ").folding(options: .caseInsensitive, locale: nil)
}

private func labelEnd(_ b: Bytes, _ start: Int) -> Int? {
  var i = start
  var length = 0
  while i < b.endIndex && length <= 999 {
    if b[i] == 91 { break }
    if b[i] == 93 { return i }
    if b[i] == 92 && i + 1 < b.endIndex && punct(b[i + 1]) { i += 1 }
    if b[i] & 192 != 128 { length += 1 }
    i += 1
  }
  return nil
}

func definition(_ input: ArraySlice<UInt8>) -> (key: String, destination: String, end: Int)? {
  let start = input.startIndex + 1
  guard input.first == 91, let close = labelEnd(input, start),
    close + 1 < input.endIndex, input[close + 1] == 58,
    let (url, end) = destination(input, spaces(input, close + 2))
  else { return nil }
  let name = key(input[start..<close])
  guard !name.isEmpty else { return nil }
  if let title = titleEnd(input, end) {
    let i = spaces(input, title, newline: false)
    if i == input.endIndex || input[i] == 10 { return (name, attribute(url), i) }
  }
  let i = spaces(input, end, newline: false)
  guard i == input.endIndex || input[i] == 10 else { return nil }
  return (name, attribute(url), i)
}

private func inlineURL(_ b: Bytes, at next: Int) -> (Bytes, Int)? {
  guard next < b.endIndex && b[next] == 40 else { return nil }
  let start = spaces(b, next + 1)
  if start < b.endIndex && b[start] == 41 { return (b[start..<start], start + 1) }
  guard let (url, end) = destination(b, start) else { return nil }
  let i = spaces(b, titleEnd(b, end) ?? end)
  guard i < b.endIndex && b[i] == 41 else { return nil }
  return (url, i + 1)
}

func inlineLinkEnd(_ b: ArraySlice<UInt8>, at i: Int) -> Int? {
  inlineURL(b, at: i)?.1
}

func resolveLink(_ b: ArraySlice<UInt8>, open: Int, close: Int, refs: [String: String])
  -> (destination: String, end: Int)?
{
  let next = close + 1
  if let (url, end) = inlineURL(b, at: next) { return (attribute(url), end) }
  guard !refs.isEmpty else { return nil }
  var label = b[(open + 1)..<close]
  var end = next
  if next < b.endIndex, b[next] == 91, let j = labelEnd(b, next + 1) {
    if j > next + 1 { label = b[(next + 1)..<j] }
    end = j + 1
  }
  guard label.count <= 3996, let url = refs[key(label)] else { return nil }
  return (url, end)
}

private func angleLink(_ b: Bytes) -> String? {
  guard let first = b.first else { return nil }
  if let colon = b.firstIndex(of: 58), alnum(first),
    (2...31).contains(colon - b.startIndex),
    b[..<colon].allSatisfy({ alnum($0) || $0 == 43 || $0 == 45 || $0 == 46 })
  {
    return decodeAttribute(b, escapes: false)
  }
  guard let at = b.firstIndex(of: 64), at > b.startIndex,
    b[..<at].allSatisfy({ alnum($0) || ".!#$%&'*+/=?^_\u{60}{|}~-".utf8.contains($0) })
  else { return nil }
  var count = 0
  for i in (at + 1)..<b.endIndex {
    if b[i] == 46 {
      guard count > 0 && b[i - 1] != 45 else { return nil }
      count = 0
    } else {
      guard alnum(b[i]) || (count > 0 && b[i] == 45) else { return nil }
      count += 1
      if count > 63 { return nil }
    }
  }
  guard count > 0 && b.last != 45 else { return nil }
  return "mailto:" + decodeAttribute(b, escapes: false)
}

// An unknown named entity remains literal but is still a separate mark.
private func trailingEntity(_ b: Bytes, amp: Int, end: Int) -> Bool {
  if b[amp + 1] == 35 { return entity(b, at: amp)?.end == end }
  return (4...50).contains(end - amp) && (97...122).contains(b[amp + 1] | 32)
    && b[(amp + 2)..<(end - 1)].allSatisfy(alnum)
}

private func urlTail(_ b: Bytes, from start: Int, inLabel: Bool) -> Int {
  var round = 0
  var square = 0
  var brace = 0
  var i = start
  while i < b.endIndex {
    let c = b[i]
    if c <= 32 || c == 60 || c == 127 || inLabel && c == 93 && square == 0 { break }
    if c >= 192,
      let scalar = String(decoding: b[i...].prefix(4), as: UTF8.self).unicodeScalars.first,
      scalar.properties.isWhitespace
    {
      break
    }
    switch c {
    case 40: round += 1
    case 41: round -= 1
    case 91: square += 1
    case 93: square -= 1
    case 123: brace += 1
    case 125: brace -= 1
    case 92 where i + 1 < b.endIndex && punct(b[i + 1]): i += 1
    default: break
    }
    i += 1
  }
  while i > start {
    let c = b[i - 1]
    if c == 41 && round < 0 {
      round += 1
    } else if c == 93 && square < 0 {
      square += 1
    } else if c == 125 && brace < 0 {
      brace += 1
    } else if c == 59, let amp = b[start..<i].suffix(50).lastIndex(of: 38),
      trailingEntity(b, amp: amp, end: i)
    {
      i = amp
      continue
    } else if !"?!.,:;*_~'\"".utf8.contains(c) {
      break
    }
    i -= 1
    if i > start && b[i - 1] == 92 { i -= 1 }
  }
  return i
}

// Returns the visible range. The caller skips angle brackets if present.
func autoLink(_ b: ArraySlice<UInt8>, at i: Int, inLabel: Bool = false) -> (
  destination: String, start: Int, end: Int
)? {
  guard i < b.endIndex else { return nil }
  if b[i] == 60 {
    var end = i + 1
    while end < b.endIndex && b[end] != 62 {
      if b[end] <= 32 || b[end] == 60 || b[end] == 127 { return nil }
      end += 1
    }
    guard end < b.endIndex, let url = angleLink(b[(i + 1)..<end]) else { return nil }
    return (url, i + 1, end)
  }
  guard alnum(b[i]) else { return nil }
  // Intraword underscores cannot open emphasis. Rejecting these boundaries
  // also prevents repeatedly scanning suffixes of a long underscored username.
  if i >= b.startIndex + 2, b[i - 1] == 95, alnum(b[i - 2]) { return nil }
  if i > b.startIndex, b[i - 1] > 32, !"({[*_~".utf8.contains(b[i - 1]) {
    guard b[i - 1] >= 128,
      String(decoding: b[..<i].suffix(4), as: UTF8.self).unicodeScalars.last?.properties
        .isWhitespace == true
    else { return nil }
  }
  var prefix = ""
  var p = i
  var email = false
  if b[i] == 104 && b[i...].starts(with: "https://".utf8) {
    p += 8
  } else if b[i] == 104 && b[i...].starts(with: "http://".utf8) {
    p += 7
  } else if b[i] == 102 && b[i...].starts(with: "ftp://".utf8) {
    p += 6
  } else if b[i] == 119 && b[i...].starts(with: "www.".utf8) {
    p += 4
    prefix = "http://"
  } else {
    email = true
    if b[i...].starts(with: "mailto:".utf8) {
      p += 7
    } else if b[i...].starts(with: "xmpp:".utf8) {
      p += 5
    } else {
      prefix = "mailto:"
    }
    guard p < b.endIndex && alnum(b[p]) else { return nil }
    while p < b.endIndex {
      if alnum(b[p]) {
        p += 1
      } else if ".-_+".utf8.contains(b[p]), p + 1 < b.endIndex, alnum(b[p + 1]) {
        p += 2
      } else {
        break
      }
    }
    guard p < b.endIndex && b[p] == 64 else { return nil }
    p += 1
  }
  guard p < b.endIndex && alnum(b[p]) else { return nil }
  var dotted = false
  while p < b.endIndex {
    if alnum(b[p]) {
      p += 1
    } else if b[p] == 45 || b[p] == 95 || b[p] == 46 {
      guard p + 1 < b.endIndex && alnum(b[p + 1]) else { break }
      if b[p] == 46 { dotted = true }
      p += 2
    } else {
      break
    }
  }
  if (email || !prefix.isEmpty) && !dotted { return nil }
  // A trailing separator before an unmatched opening parenthesis does not
  // complete a hostname component.
  if p + 1 < b.endIndex, b[p + 1] == 40,
    b[p] == 46 || b[p] == 45 || (b[p] == 95 && (i == b.startIndex || b[i - 1] != 95))
  {
    return nil
  }
  if !email, p + 1 < b.endIndex, b[p] == 58, (48...57).contains(b[p + 1]) {
    p += 2
    while p < b.endIndex && (48...57).contains(b[p]) { p += 1 }
  }
  if !email && p < b.endIndex && "/?#".utf8.contains(b[p]) {
    p = urlTail(b, from: p, inLabel: inLabel)
  } else if p < b.endIndex && b[p] > 32 && !")}]!.?,;*_~".utf8.contains(b[p]) {
    if b[p] >= 128 {
      guard
        String(decoding: b[p...].prefix(4), as: UTF8.self).unicodeScalars.first?.properties
          .isWhitespace == true
      else { return nil }
    } else if email || !":'\"<".utf8.contains(b[p]) {
      return nil
    }
  }
  if email && p < b.endIndex && "*_~".utf8.contains(b[p]),
    i == b.startIndex || b[i - 1] != b[p]
  {
    return nil
  }
  if p < b.endIndex && b[p] == 0 { return nil }
  return (prefix + decodeAttribute(b[i..<p], escapes: false), i, p)
}
