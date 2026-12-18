import Foundation

// Delimiter precedence and flanking follow the pinned MD4C implementation.
// Offsets in marks refer to source bytes; span ranges are assigned only while rendering.
private typealias Bytes = ArraySlice<UInt8>

private enum Action {
    case replace(String)
    case code(Range<Int>)
    case link(String?)
    case endLink
    case auto(String, Range<Int>)
    case literal
    case delimiter
}

private struct Mark {
    let start: Int
    let end: Int
    var action: Action
    var closes = 0
    var consumed = 0
    var first = -1
    var previous = -1
}

private struct Pair {
    let width: Int
    let next: Int
}

private func punctuation(_ c: UInt8) -> Bool {
    switch c {
    case 33...47, 58...64, 91...96, 123...126: true
    default: false
    }
}

@inline(__always)
private func level(_ bytes: Bytes, _ i: Int) -> Int {
    guard i >= bytes.startIndex, i < bytes.endIndex else { return 0 }
    let c = bytes[i]
    if c < 128 { return c == 32 || (9...13).contains(c) ? 0 : (punctuation(c) ? 1 : 2) }
    var p = i
    while p > bytes.startIndex && bytes[p] & 192 == 128 { p -= 1 }
    let count = bytes[p] < 224 ? 2 : (bytes[p] < 240 ? 3 : 4)
    let scalar = String(decoding: bytes[p..<min(p + count, bytes.endIndex)], as: UTF8.self)
        .unicodeScalars.first!
    if scalar.properties.isWhitespace { return 0 }
    switch scalar.properties.generalCategory {
    case .connectorPunctuation, .dashPunctuation, .openPunctuation, .closePunctuation,
        .initialPunctuation, .finalPunctuation, .otherPunctuation,
        .otherSymbol, .currencySymbol, .mathSymbol, .modifierSymbol:
        return 1
    default: return 2
    }
}

struct InlineWorkspace {
    fileprivate var heads: [Int] = []
    fileprivate var marks: [Mark] = []
    fileprivate var pairs: [Pair] = []
    fileprivate var stack: [Int] = []
    fileprivate var links: [Bool] = []
    fileprivate var brackets: [(mark: Int, image: Bool)] = []
}

// With no @ present only these bytes can start markup, close a link
// or begin a permissive http, ftp or www autolink.
private let inlineTrigger: [Bool] = {
    var table = Array(repeating: false, count: 256)
    for c in [0, 10, 33, 38, 42, 60, 91, 92, 93, 95, 96, 102, 104, 119, 126] {
        table[c] = true
    }
    return table
}()

private func breakText(_ bytes: Bytes, from start: Int, to end: Int) -> String {
    let hard = end < bytes.endIndex && bytes[end] == 10 && end - start >= 2
        && bytes[end - 1] == 32 && bytes[end - 2] == 32
    return hard ? "\n" : " "
}

private struct InlineScanner {
    let bytes: Bytes
    var marks: [Mark] = []
    var pairs: [Pair] = []
    var brackets: [(mark: Int, image: Bool)] = []
    private var ticks: [Int: Int] = [:]
    private var exhausted = false
    private var hasDelimiters = false

    init(_ input: Bytes) { bytes = input }

    // A failed search records the last occurrence of every other run length
    // so unmatched runs in an unfinished reply don't rescan the same suffix.
    private mutating func closer(_ start: Int, _ width: Int) -> Int? {
        if exhausted && (ticks[width] ?? -1) < start { return nil }
        var p = start
        while p < bytes.endIndex {
            if bytes[p] != 96 {
                p += 1
                continue
            }
            let begin = p
            repeat { p += 1 } while p < bytes.endIndex && bytes[p] == 96
            if p - begin == width { return begin }
            if !exhausted && p - begin < 32 { ticks[p - begin] = begin }
        }
        exhausted = true
        return nil
    }

    mutating func scan(_ refs: [String: String]) -> Bool {
        let email = bytes.contains(64)
        let special = inlineTrigger

        var lastLink = -1
        var i = bytes.startIndex
        let end = bytes.endIndex
        while i < end {
            guard marks.count < 524_288 else { return false }
            let c = bytes[i]
            let start = i
            i += 1
            if !email && !special[Int(c)] { continue }
            if c == 60 || (email && c < 128)
                || (i < end && ((c == 104 || c == 102) && bytes[i] == 116 || c == 119 && bytes[i] == 119))
            {
                if c == 60 || start == bytes.startIndex || level(bytes, start - 1) < 2,
                    let match = autoLink(bytes, at: start, inLabel: !brackets.isEmpty)
                {
                    i = match.end + (c == 60 ? 1 : 0)
                    marks.append(
                        Mark(start: start, end: i, action: .auto(match.destination, match.start..<match.end)))
                    continue
                }
            }
            switch c {
            case 0:
                marks.append(Mark(start: start, end: i, action: .replace("�")))
            case 92 where i < end && (punctuation(bytes[i]) || bytes[i] == 10):
                let newline = bytes[i] == 10
                marks.append(
                    Mark(start: start, end: newline ? i + 1 : i, action: .replace(newline ? "\n" : "")))
                i += 1
            case 10:
                var p = start
                while p > bytes.startIndex && (bytes[p - 1] == 32 || bytes[p - 1] == 9) { p -= 1 }
                let text = breakText(bytes, from: p, to: start)
                marks.append(Mark(start: p, end: i, action: .replace(text)))
            case 38:
                if let match = entity(bytes, at: start) {
                    i = match.end
                    marks.append(Mark(start: start, end: i, action: .replace(match.text)))
                }
            case 96:
                while i < end && bytes[i] == c { i += 1 }
                let width = i - start
                // MD4C caps opener lengths to bound failed closing searches.
                if width <= 32, let stop = closer(i, width) {
                    var code = bytes[i..<stop]
                    var breakAfterCode = false
                    if code.last == 32 || code.last == 10 {
                        // The block parser trims trailing horizontal whitespace
                        // for delimiter recognition but preserves it inside code.
                        // A line ending just after the opener consumes that padding.
                        let content = code.drop(while: { $0 == 32 || $0 == 9 })
                        let lineStart = content.first == 10
                        let body = lineStart ? content : code
                        if lineStart || code.first == 32,
                           body.contains(where: { $0 != 32 && $0 != 10 })
                        {
                            breakAfterCode = code.last == 10 && code.count > 1
                                && bytes[stop - 2] != 32 && bytes[stop - 2] != 9
                            code = body.dropFirst().dropLast()
                        }
                    }
                    i = stop + width
                    marks.append(Mark(start: start, end: i, action: .code(code.startIndex..<code.endIndex)))
                    // MD4C can deliver this boundary as a break after the
                    // span, outside its UTF-16 range.
                    if breakAfterCode && i < end {
                        let after = i
                        while i < end && (bytes[i] == 32 || bytes[i] == 9) { i += 1 }
                        let text = breakText(bytes, from: after, to: i)
                        marks.append(Mark(start: after, end: i, action: .replace(text)))
                    }
                }
            case 42, 95, 126:
                while i < end && bytes[i] == c { i += 1 }
                if c != 126 || i - start <= 2 {
                    hasDelimiters = true
                    marks.append(Mark(start: start, end: i, action: .delimiter))
                }
            case 33 where i < end && bytes[i] == 91, 91:
                if c == 33 { i += 1 }
                brackets.append((marks.count, c == 33))
                marks.append(Mark(start: start, end: i, action: .literal))
            case 93:
                guard let bracket = brackets.popLast(), bracket.image || bracket.mark > lastLink else {
                    continue
                }
                let open = marks[bracket.mark].end - 1
                guard let match = resolveLink(bytes, open: open, close: start, refs: refs) else { continue }
                if !bracket.image { lastLink = bracket.mark }
                // A link or image with a URL as the entire label owns the
                // destination. MD4C retains an autolink in a longer label.
                if marks.count == bracket.mark + 2, bytes[open + 1] != 60,
                   case .auto = marks[bracket.mark + 1].action,
                   marks[bracket.mark + 1].start == open + 1,
                   marks[bracket.mark + 1].end == start {
                    marks[bracket.mark + 1].action = .literal
                }
                marks[bracket.mark].action = .link(bracket.image ? nil : match.destination)
                i = match.end
                marks.append(Mark(start: start, end: i, action: .endLink))
            default: break
            }
        }
        return true
    }

    // Opener stacks by character, original width modulo three, and whether
    // a run can also close. A match discards all intervening openers.
    mutating func resolve(_ heads: inout [Int]) {
        guard hasDelimiters else { return }
        if heads.isEmpty {
            heads = Array(repeating: -1, count: 14)
        } else {
            for i in heads.indices { heads[i] = -1 }
        }
        var boundaries: [Int] = []
        for n in marks.indices {
            switch marks[n].action {
            case .link:
                boundaries.append(n)
                continue
            case .endLink:
                let boundary = boundaries.removeLast()
                for s in heads.indices {
                    while heads[s] > boundary { heads[s] = marks[heads[s]].previous }
                }
                continue
            case .delimiter: break
            default: continue
            }
            let start = marks[n].start
            let end = marks[n].end
            let c = bytes[start]
            let left = level(bytes, start - 1)
            let right = level(bytes, end)
            if c == 95 && left == 2 && right == 2 { continue }
            let strike = c == 126
            let open = strike ? left < 2 : right > 0 && right >= left
            let close = strike ? right < 2 : left > 0 && left >= right
            let width = end - start
            let first = strike ? 11 + width : (c == 42 ? 0 : 6)
            var remaining = width
            while close && remaining > 0 {
                var k = boundaries.last ?? -1
                let floor = k
                for s in first..<(first + (strike ? 1 : 6)) {
                    if !strike && (open || s - first >= 3) && width % 3 != 0 && (width + s) % 3 == 0 {
                        continue
                    }
                    k = max(k, heads[s])
                }
                if k == floor { break }
                let available = marks[k].end - marks[k].start - marks[k].consumed
                let used = min(available, remaining)
                let cutoff = used == available ? k - 1 : k
                for s in heads.indices {
                    while heads[s] > cutoff { heads[s] = marks[heads[s]].previous }
                }
                pairs.append(Pair(width: used, next: marks[k].first))
                marks[k].first = pairs.count - 1
                marks[k].consumed += used
                marks[n].closes += strike ? 1 : (used + 1) / 2
                marks[n].consumed += used
                remaining -= used
            }
            if open && remaining > 0 {
                let slot = strike ? first : first + width % 3 + (close ? 3 : 0)
                marks[n].previous = heads[slot]
                heads[slot] = n
            }
        }
    }
}

extension Output {
    private mutating func beginInline(_ kind: MarkdownInline.Kind, _ stack: inout [Int]) {
        nodesRemaining -= 1
        if case .link(let url) = kind { linkBytesRemaining -= url.utf8.count }
        stack.append(inlines.count)
        inlines.append(MarkdownInline(kind: kind, range: NSRange(location: offset, length: 0)))
    }

    private mutating func endInline(_ stack: inout [Int]) {
        let index = stack.removeLast()
        let span = inlines[index]
        let start = span.range.location
        inlines[index] = MarkdownInline(
            kind: span.kind, range: NSRange(location: start, length: offset - start))
    }

    mutating func inline(_ input: ArraySlice<UInt8>, refs: [String: String]) {
        if plain(input) {
            append(input)
            return
        }
        var scanner = InlineScanner(input)
        swap(&scanner.marks, &workspace.marks)
        swap(&scanner.pairs, &workspace.pairs)
        swap(&scanner.brackets, &workspace.brackets)
        guard scanner.scan(refs) else {
            nodesRemaining = -1
            return
        }
        if scanner.marks.isEmpty {
            append(input)
            return
        }
        scanner.resolve(&workspace.heads)
        var cursor = input.startIndex
        var stack: [Int] = []
        var links: [Bool] = []
        swap(&stack, &workspace.stack)
        swap(&links, &workspace.links)
        var openerEnd = -1
        for mark in scanner.marks {
            if nodesRemaining < 0 || linkBytesRemaining < 0 { return }
            if case .literal = mark.action { continue }
            if case .delimiter = mark.action, mark.consumed == 0 { continue }
            if cursor < mark.start { append(input[cursor..<mark.start]) }
            cursor = mark.end
            switch mark.action {
            case .literal: break
            case .replace(let s): append(s)
            case .code(let range):
                let code = input[range]
                beginInline(.code, &stack)
                var start = code.startIndex
                for i in code.indices where code[i] == 10 {
                    append(code[start..<i])
                    append(" ")
                    start = i + 1
                }
                append(code[start...])
                endInline(&stack)
            case .auto(let destination, let range):
                let precededByDelimiter = mark.start > input.startIndex
                    && [42, 95, 126].contains(input[mark.start - 1])
                if input[mark.start] == 60 || !precededByDelimiter || openerEnd == mark.start {
                    beginInline(.link(destination: destination), &stack)
                    append(input[range])
                    endInline(&stack)
                } else {
                    append(input[mark.start..<mark.end])
                }
            case .link(let destination):
                links.append(destination != nil)
                if let destination { beginInline(.link(destination: destination), &stack) }
            case .endLink:
                if links.removeLast() { endInline(&stack) }
            case .delimiter:
                for _ in 0..<mark.closes { endInline(&stack) }
                append(input[(mark.start + mark.consumed)..<mark.end])
                if mark.first >= 0 { openerEnd = mark.end }
                var index = mark.first
                while index >= 0 {
                    let pair = scanner.pairs[index]
                    if input[mark.start] == 126 {
                        beginInline(.strikethrough, &stack)
                    } else {
                        if pair.width % 2 == 1 { beginInline(.emphasis, &stack) }
                        for _ in 0..<(pair.width / 2) {
                            if nodesRemaining < 0 { return }
                            beginInline(.strong, &stack)
                        }
                    }
                    index = pair.next
                }
            }
        }
        append(input[cursor...])
        scanner.marks.removeAll(keepingCapacity: true)
        scanner.pairs.removeAll(keepingCapacity: true)
        scanner.brackets.removeAll(keepingCapacity: true)
        swap(&scanner.marks, &workspace.marks)
        swap(&scanner.pairs, &workspace.pairs)
        swap(&scanner.brackets, &workspace.brackets)
        swap(&stack, &workspace.stack)
        swap(&links, &workspace.links)
    }
}

private func plain(_ input: Bytes) -> Bool {
    var i = input.startIndex
    while i < input.endIndex {
        let b = input[i]
        i += 1
        switch b {
        case 0, 10, 38, 42, 60, 64, 91, 92, 95, 96, 126: return false
        case 104, 102: if i < input.endIndex && input[i] == 116 { return false }
        case 119: if i < input.endIndex && input[i] == 119 { return false }
        default: break
        }
    }
    return true
}
