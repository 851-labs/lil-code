import AppKit
import Testing

@testable import LilCodeTranscript

@Test func appendingAndTruncatingHeightIndexRetainsPrefixSums() {
    var index = HeightIndex([])
    var values: [CGFloat] = []
    for end in [1, 2, 3, 32, 17, 73, 72, 64, 65, 127, 1, 256, 3, 0, 15] {
        if end < index.count {
            index.truncate(to: end)
            values.removeSubrange(end...)
        } else {
            while values.count < end {
                let value = CGFloat((values.count * 5 + end) % 19)
                index.append(value)
                values.append(value)
            }
        }
        if end > 0 {
            values[end / 2] += 5
            index[end / 2] = values[end / 2]
        }
        let reference = HeightIndex(values)
        #expect(index.count == end)
        for i in 0...end {
            let y = reference.offset(i)
            #expect(index.offset(i) == y && index.index(at: y) == reference.index(at: y))
        }
    }
}

@MainActor private func makeRenderer() -> TranscriptRenderer {
    _ = NSApplication.shared
    return TranscriptRenderer(
        history: [], reply: [], theme: TranscriptTheme(appearance: NSAppearance(named: .darkAqua)!))
}

@Test @MainActor func changingMarkupAlwaysMatchesAFullRebuild() throws {
    let renderer = makeRenderer()
    let revisions = [
        "",
        "# Title\n\nA **label**",
        "# Title\n\nA label",
        "# Title\n\nA *label*",
        "# Title\n\nA [label][target]",
        "# Title\n\nA [label][target]\n\n[target]: /first",
        "# Title\n\nA [label][target]\n\n[target]: /second",
        "# Title\n\ne\u{301} and 🌇",
        "# Title\n\né and 🌇",
        "## Title\n\né and 🌇",
        "## Title\n\né and 🌇\n\n~~~swift\nlet open = \"",
        "## Title\n\né and 🌇\n\n~~~swift\nlet open = \"✓\"\n~~~",
        "## Title\n\né and 🌇\n\n~~~swift\nlet open = \"✓\"\n~~~\n\n- β\n- γ",
        "## Title\n\né and 🌇\n\n---\n",
        "## Title",
        "",
    ]
    for text in revisions + revisions.reversed() {
        renderer.replaceMarkdownReply("active", source: text)
        #expect(renderer.replyMatches(TranscriptBlock.markdown("active", source: text)))
        let frame = try renderer.render(size: CGSize(width: 340, height: 162))
        #expect(frame.following && frame.top == max(0, frame.documentHeight - 162))
    }
}

@Test @MainActor func unchangedRowsKeepTheirMountAndAnchorWhileAReplyGrows() throws {
    let renderer = makeRenderer()
    var text = (0..<300).map { "\($0) **first** line\n\n" }.joined()
    #expect(renderer.replaceMarkdownReply("active", source: text) == 300)
    let size = CGSize(width: 400, height: 178)
    _ = try renderer.render(size: size)
    renderer.jump(TextPosition("active/13", 0))
    let first = try renderer.render(size: size)
    let retained = try #require(renderer.mounts["active/13"])
    let oldAnchor = renderer.anchor
    let selection = TranscriptSelection(TextPosition("active/13", 0), TextPosition("active/85", 2))
    renderer.selection = selection
    let copy = renderer.copy(selection)
    for change in ["Hello", " **world", "**", "\n\n~~~rust\nfn foo", "() {}\n~~~\n\n"] {
        text += change
        #expect(renderer.replaceMarkdownReply("active", source: text) == 1)
        let next = try renderer.render(size: size)
        #expect(next.top == first.top && renderer.anchor == oldAnchor)
        #expect(renderer.mounts["active/13"] === retained)
        #expect(renderer.copy(selection) == copy)
        #expect(renderer.replyMatches(TranscriptBlock.markdown("active", source: text)))
    }
    let replacement = TranscriptBlock.tool("tool", title: "Read", children: [.paragraph("child", "A")])
    renderer.replaceReply([replacement])
    renderer.toggle("tool")
    renderer.replaceMarkdownReply("other", source: "## New")
    #expect(renderer.replyMatches(TranscriptBlock.markdown("other", source: "## New")))
}
