// Adapted from the MD4C table rules, Copyright © 2016-2026 Martin Mitáš (MIT).

private func tableSpace(_ byte: UInt8) -> Bool {
  byte == 32 || byte == 9 || byte == 11 || byte == 12
}

/// One dash suffices, but at least one pipe is required, even for a single column.
func tableAlignments(_ input: ArraySlice<UInt8>) -> [MarkdownCell.Alignment]? {
  var bytes = input
  func consume(_ byte: UInt8) -> Bool {
    guard bytes.first == byte else { return false }
    bytes.removeFirst()
    return true
  }
  func spaces() {
    while let b = bytes.first, tableSpace(b) { bytes.removeFirst() }
  }
  spaces()
  var pipe = consume(124)
  if pipe { spaces() }
  var result = [MarkdownCell.Alignment]()
  repeat {
    let left = consume(58)
    guard consume(45), result.count < 65_535 else { return nil }
    while consume(45) {}
    let right = consume(58)
    result.append(left ? (right ? .center : .left) : (right ? .right : .unspecified))
    spaces()
    if bytes.isEmpty { break }
    guard consume(124) else { return nil }
    pipe = true
    spaces()
  } while !bytes.isEmpty
  return pipe ? result : nil
}

/// Mirror MD4C's sparse-table protection before allocating empty cells.
func tableIsSparse(columns: Int, lines: Int, bytes: Int) -> Bool {
  columns > 32 && lines > 4096 / columns && (bytes + lines) / columns < lines / 4
}

/// Match equal backtick runs. Inside code, even escaped backticks can close.
/// Cache failures so each supported width scans the remaining row at most once.
private func afterTicks(_ row: ArraySlice<UInt8>, start: Int, failed: inout UInt64) -> Int {
  var end = start + 1
  while end < row.endIndex, row[end] == 96 { end += 1 }
  let width = end - start
  guard width <= 32 else { return end }
  let mask: UInt64 = 1 << width
  guard failed & mask == 0 else { return end }
  var i = end
  while i < row.endIndex {
    if row[i] != 96 {
      i += 1
      continue
    }
    let begin = i
    repeat { i += 1 } while i < row.endIndex && row[i] == 96
    if i - begin == width { return i }
  }
  failed |= mask
  return end
}

func tableCells(_ row: ArraySlice<UInt8>, columns: Int) -> [ArraySlice<UInt8>] {
  var result = [ArraySlice<UInt8>]()
  tableCells(row, columns: columns, into: &result)
  return result
}

func tableCells(_ row: ArraySlice<UInt8>, columns: Int, into result: inout [ArraySlice<UInt8>]) {
  result.removeAll(keepingCapacity: true)
  result.reserveCapacity(columns)
  var start = row.startIndex
  let end = row.endIndex
  while start < end, tableSpace(row[start]) { start += 1 }
  if start < end, row[start] == 124 { start += 1 }
  var i = start
  var failed: UInt64 = 0
  var brackets = 0
  while i < end, result.count < columns {
    switch row[i] {
    case 92:
      i += min(2, end - i)
    case 96:
      i = afterTicks(row, start: i, failed: &failed)
    case 124:
      result.append(trimCell(row[start..<i]))
      i += 1
      start = i
    case 91:
      brackets += 1
      i += 1
    case 93 where brackets > 0:
      // Label pipes still split cells. Only a resolved destination hides pipes.
      brackets -= 1
      i = inlineLinkEnd(row, at: i + 1) ?? i + 1
    case 60:
      if let link = autoLink(row, at: i) {
        i = link.end + 1
      } else {
        i += 1
      }
    default:
      i += 1
    }
  }
  if result.count < columns, start < end {
    result.append(trimCell(row[start..<end]))
  }
  while result.count < columns { result.append(row[end...]) }
}

private func trimCell(_ bytes: ArraySlice<UInt8>) -> ArraySlice<UInt8> {
  var cell = bytes
  while let b = cell.first, tableSpace(b) { cell.removeFirst() }
  while let b = cell.last, tableSpace(b) { cell.removeLast() }
  return cell
}
