import CMD4C
import Foundation

/// Parses an immutable snapshot of one reply, including an unfinished final block.
/// For streaming, call again with the complete updated reply on a worker task.
public enum MarkdownParser {
    public static func parse(_ source: String) -> MarkdownDocument {
        let count = source.utf8.count
        // MD4C uses 32-bit internal offsets. Bound both input and output work and
        // retain the original text if the parser declines a pathological reply.
        guard count > 0, count <= 16 * 1024 * 1024 else { return plain(source) }

        var parser = MD_PARSER()
        parser.flags = UInt32(
            MD_FLAG_NOHTMLSPANS | MD_FLAG_NOHTMLBLOCKS | MD_FLAG_TABLES | MD_FLAG_TASKLISTS | MD_FLAG_STRIKETHROUGH
                | MD_FLAG_PERMISSIVEURLAUTOLINKS | MD_FLAG_PERMISSIVEEMAILAUTOLINKS
                | MD_FLAG_PERMISSIVEWWWAUTOLINKS)
        parser.enter_block = { kind, detail, context in
            guard let context else { return 1 }
            return context.assumingMemoryBound(to: Builder.self).pointee.enterBlock(kind, detail)
        }
        parser.leave_block = { kind, _, context in
            guard let context else { return 1 }
            context.assumingMemoryBound(to: Builder.self).pointee.leaveBlock(kind)
            return 0
        }
        parser.enter_span = { kind, detail, context in
            guard let context else { return 1 }
            return context.assumingMemoryBound(to: Builder.self).pointee.enterSpan(kind, detail)
        }
        parser.leave_span = { kind, _, context in
            guard let context else { return 1 }
            context.assumingMemoryBound(to: Builder.self).pointee.leaveSpan(kind)
            return 0
        }
        parser.text = { kind, bytes, size, context in
            guard let context, let bytes else { return 1 }
            context.assumingMemoryBound(to: Builder.self).pointee.append(
                kind, UnsafeRawBufferPointer(start: bytes, count: Int(size)))
            return 0
        }

        // md_parse is synchronous. No callback stores pointers to MD4C's scratch
        // buffers, the input string or another parse's state.
        var builder = Builder()
        builder.text.reserveCapacity(count)
        let status = source.withCString { input in
            withUnsafeMutablePointer(to: &builder) { md_parse(input, UInt32(count), &parser, $0) }
        }
        guard status == 0 else { return plain(source) }
        return MarkdownDocument(text: builder.text, blocks: builder.blocks, inlines: builder.inlines)
    }

    private static func plain(_ source: String) -> MarkdownDocument {
        let paragraph = MarkdownBlock(
            kind: .paragraph, range: NSRange(location: 0, length: source.utf16.count),
            quoteDepth: 0, listDepth: 0, listMarker: nil, taskChecked: nil)
        return MarkdownDocument(text: source, blocks: source.isEmpty ? [] : [paragraph], inlines: [])
    }
}

private struct Builder {
    var text = ""
    var blocks: [MarkdownBlock] = []
    var inlines: [MarkdownInline] = []

    private struct List {
        var next: Int?
        var delimiter: String
    }

    private var offset = 0
    private var blockStart = 0
    private var kind: MarkdownBlock.Kind?
    private var quoteDepth = 0
    private var lists: [List] = []
    private var marker: String?
    private var checked: Bool?
    private var cells: [MarkdownCell] = []
    private var cellStart = 0
    private var alignment: MarkdownCell.Alignment = .unspecified
    private var header = false
    private var openSpans: [(type: MD_SPANTYPE, index: Int)] = []
    private var nodesRemaining = 262_144
    private var linkBytesRemaining = 16 * 1024 * 1024

    mutating func enterBlock(_ type: MD_BLOCKTYPE, _ detail: UnsafeMutableRawPointer?) -> Int32 {
        guard nodesRemaining > 0 else { return 1 }
        nodesRemaining -= 1
        // MD4C omits paragraph callbacks inside tight lists. Flush that implied
        // paragraph before entering another block, but keep a table row open.
        if type != MD_BLOCK_TH && type != MD_BLOCK_TD { finish() }
        switch type {
        case MD_BLOCK_QUOTE:
            quoteDepth += 1
        case MD_BLOCK_UL, MD_BLOCK_OL:
            finishEmptyItem()
            if type == MD_BLOCK_OL, let info = detail?.assumingMemoryBound(to: MD_BLOCK_OL_DETAIL.self).pointee {
                let delimiter = Unicode.Scalar(UInt8(bitPattern: info.mark_delimiter))
                lists.append(List(next: Int(info.start), delimiter: String(delimiter)))
            } else {
                lists.append(List(next: nil, delimiter: "•"))
            }
        case MD_BLOCK_LI:
            guard var list = lists.popLast() else { return 1 }
            if let next = list.next {
                marker = String(next) + list.delimiter
                list.next = next + 1
            } else {
                marker = list.delimiter
            }
            lists.append(list)
            if let info = detail?.assumingMemoryBound(to: MD_BLOCK_LI_DETAIL.self).pointee, info.is_task != 0 {
                checked = info.task_mark != UInt8(ascii: " ")
            }
        case MD_BLOCK_H:
            guard let info = detail?.assumingMemoryBound(to: MD_BLOCK_H_DETAIL.self).pointee else { return 1 }
            begin(.heading(level: Int(info.level)))
        case MD_BLOCK_HR:
            begin(.thematicBreak)
        case MD_BLOCK_P:
            begin(.paragraph)
        case MD_BLOCK_CODE:
            guard let info = detail?.assumingMemoryBound(to: MD_BLOCK_CODE_DETAIL.self).pointee else { return 1 }
            let language = attribute(info.lang)
            begin(.code(language: language.isEmpty ? nil : language, info: attribute(info.info)))
        case MD_BLOCK_TR:
            begin(.tableRow(header: false, cells: []))
            cells = []
            header = false
        case MD_BLOCK_TH, MD_BLOCK_TD:
            if !cells.isEmpty { append("\t") }
            cellStart = offset
            header = type == MD_BLOCK_TH
            switch detail?.assumingMemoryBound(to: MD_BLOCK_TD_DETAIL.self).pointee.align {
            case MD_ALIGN_LEFT: alignment = .left
            case MD_ALIGN_CENTER: alignment = .center
            case MD_ALIGN_RIGHT: alignment = .right
            default: alignment = .unspecified
            }
        default: break
        }
        return 0
    }

    mutating func leaveBlock(_ type: MD_BLOCKTYPE) {
        if type == MD_BLOCK_TH || type == MD_BLOCK_TD {
            cells.append(MarkdownCell(range: range(from: cellStart), alignment: alignment))
            return
        }
        finish()
        switch type {
        case MD_BLOCK_LI: finishEmptyItem()
        case MD_BLOCK_QUOTE: quoteDepth -= 1
        case MD_BLOCK_UL, MD_BLOCK_OL: _ = lists.popLast()
        default: break
        }
    }

    private mutating func begin(_ block: MarkdownBlock.Kind) {
        if !blocks.isEmpty { append("\n") }
        blockStart = offset
        kind = block
    }

    private mutating func finishEmptyItem() {
        if marker != nil {
            begin(.paragraph)
            finish()
        }
    }

    private mutating func finish() {
        guard var block = kind else { return }
        switch block {
        case .code:
            // MD4C appends a newline to every code line, even at an open fence.
            if offset > blockStart, text.last == "\n" {
                text.removeLast()
                offset -= 1
            }
        case .tableRow:
            block = .tableRow(header: header, cells: cells)
        default: break
        }
        blocks.append(
            MarkdownBlock(
                kind: block, range: range(from: blockStart), quoteDepth: quoteDepth,
                listDepth: lists.count, listMarker: marker, taskChecked: checked))
        kind = nil
        marker = nil
        checked = nil
    }

    mutating func enterSpan(_ type: MD_SPANTYPE, _ detail: UnsafeMutableRawPointer?) -> Int32 {
        guard nodesRemaining > 0 else { return 1 }
        nodesRemaining -= 1
        if kind == nil { begin(.paragraph) }
        let style: MarkdownInline.Kind
        switch type {
        case MD_SPAN_EM: style = .emphasis
        case MD_SPAN_STRONG: style = .strong
        case MD_SPAN_CODE: style = .code
        case MD_SPAN_DEL: style = .strikethrough
        case MD_SPAN_A:
            guard let link = detail?.assumingMemoryBound(to: MD_SPAN_A_DETAIL.self).pointee else { return 1 }
            // One reference definition may be expanded thousands of times.
            linkBytesRemaining -= Int(link.href.size)
            guard linkBytesRemaining >= 0 else { return 1 }
            style = .link(destination: attribute(link.href))
        default: return 0  // Images contribute alt text only.
        }
        openSpans.append((type, inlines.count))
        inlines.append(MarkdownInline(kind: style, range: range(from: offset)))
        return 0
    }

    mutating func leaveSpan(_ type: MD_SPANTYPE) {
        guard let open = openSpans.last, open.type == type else { return }
        openSpans.removeLast()
        let span = inlines[open.index]
        inlines[open.index] = MarkdownInline(kind: span.kind, range: range(from: span.range.location))
    }

    private func range(from start: Int) -> NSRange {
        NSRange(location: start, length: offset - start)
    }

    private mutating func append(_ value: String) {
        text.append(value)
        offset += value.utf16.count
    }

    mutating func append(_ type: MD_TEXTTYPE, _ bytes: UnsafeRawBufferPointer) {
        if kind == nil { begin(.paragraph) }
        switch type {
        case MD_TEXT_SOFTBR: append(" ")
        case MD_TEXT_BR: append("\n")
        default: append(decode(type, bytes))
        }
    }
}
