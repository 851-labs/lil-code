import Foundation
import MarkdownBlocks
import SourceHighlights

struct Reply<T> {
    let doc: MarkdownDocument
    let captures: [T]

    var count: Int { doc.blocks.count + doc.inlines.count + captures.count }
}

/// Keep the Markdown parser, slicing and output contract fixed. Each
/// highlighter can use its own public API to append globally placed names.
extension Engines {
    private func regions(_ doc: MarkdownDocument) throws -> CodeRegions {
        let fences: [CodeRegions.Region] = doc.blocks.compactMap { block in
            guard case .code(let tag?, _) = block.kind else { return nil }
            return .init(range: block.range, language: tag)
        }
        return try CodeRegions(doc.text, regions: fences)
    }

    private func document<T>(_ text: String, indexed: Bool,
                             append: (String, String, Int, inout [T]) throws -> Void) throws -> Reply<T> {
        let doc = MarkdownParser.parse(text)
        var captures = [T]()
        if indexed {
            let code = try regions(doc)
            for (i, region) in code.regions.enumerated() {
                try append(code[i], region.language, region.range.location, &captures)
            }
            return Reply(doc: doc, captures: captures)
        }
        let value = doc.text as NSString
        for block in doc.blocks {
            guard case .code(let language?, _) = block.kind else { continue }
            let snippet = value.substring(with: block.range)
            try append(snippet, language, block.range.location, &captures)
        }
        return Reply(doc: doc, captures: captures)
    }

    @inline(never)
    func rustReply(_ text: String, indexed: Bool = false) throws -> Reply<Positioned> {
        return try document(text, indexed: indexed) { code, tag, offset, output in
            let spans = try rust.highlight(code, language: tag)
            output.reserveCapacity(output.count + spans.count)
            for span in spans {
                let r = NSRange(location: span.range.location + offset, length: span.range.length)
                output.append(Positioned(range: r, name: span.name))
            }
        }
    }

    @inline(never)
    func firstReply(_ text: String, indexed: Bool = false) throws -> Reply<Positioned> {
        return try document(text, indexed: indexed) { code, tag, offset, output in
            let spans = try first.highlight(code, language: tag)
            output.reserveCapacity(output.count + spans.count)
            for span in spans {
                let r = NSRange(location: span.range.location + offset, length: span.range.length)
                output.append(Positioned(range: r, name: span.name))
            }
        }
    }

    @inline(never)
    func directReply(_ text: String, indexed: Bool = false) throws -> Reply<NamedHighlight> {
        if indexed {
            let doc = MarkdownParser.parse(text)
            let code = try regions(doc)
            return Reply(doc: doc, captures: try direct.highlight(in: code))
        }
        return try document(text, indexed: indexed) { code, tag, offset, output in
            try direct.appendNamed(code, language: tag, offset: offset, to: &output)
        }
    }

    @inline(never)
    func wasmReply(_ text: String, indexed: Bool = false) throws -> Reply<WasmToken> {
        return try document(text, indexed: indexed) { code, tag, offset, output in
            try wasm.appendNamed(code, language: tag, offset: offset, to: &output)
        }
    }

    func checkDisplay(_ f: Fixture, indexed: Bool) throws -> Int {
        let rust = try rustReply(f.text)
        // Both variants must match the same original NSString pipeline.
        let first = try firstReply(f.text, indexed: indexed)
        if indexed {
            let alternate = try rustReply(f.text, indexed: true)
            guard alternate.doc == rust.doc, alternate.captures == rust.captures else {
                throw CheckError.mismatch("reference region " + f.id)
            }
        }
        let direct = try directReply(f.text, indexed: indexed)
        let wasm = try wasmReply(f.text, indexed: indexed)
        guard [first.doc, direct.doc, wasm.doc].allSatisfy({
            $0 == rust.doc && $0.text.utf8.elementsEqual(rust.doc.text.utf8)
        }), first.captures == rust.captures, direct.count == rust.count, wasm.count == rust.count,
              f.group != "files" || !rust.captures.isEmpty
        else { throw CheckError.mismatch(f.id) }
        for (i, expected) in rust.captures.enumerated() {
            guard direct.captures[i].name == expected.name, direct.captures[i].range == expected.range,
                  wasm.captures[i].name == expected.name, wasm.captures[i].range == expected.range
            else { throw CheckError.mismatch("display span \(i) in " + f.id) }
        }
        return rust.count
    }
}
