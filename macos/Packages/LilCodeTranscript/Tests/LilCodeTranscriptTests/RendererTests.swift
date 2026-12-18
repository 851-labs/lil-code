import AppKit
import CoreText
import Foundation
import Testing

@testable import LilCodeTranscript

private var library: URL? {
    ProcessInfo.processInfo.environment["RUNE_LIBRARY"].map { URL(fileURLWithPath: $0) }
}

private struct Sample: Encodable {
    let historyMessages: Int
    let fenceLines: Int
    let scene: String
    let metrics: ViewportMetrics
    let width = 680
    let height = 430
    let overscan = 60
    let scale = 2
    let highlighted: Bool

    init(_ count: Int, _ label: String, _ frame: TranscriptFrame) {
        historyMessages = count
        fenceLines = count
        scene = label
        metrics = frame.metrics
        highlighted = library != nil
    }
}

@MainActor private func theme() -> TranscriptTheme {
    _ = NSApplication.shared
    return TranscriptTheme(appearance: NSAppearance(named: .darkAqua)!)
}

@Test @MainActor func boundedAtBothLevels() throws {
    var samples = [Sample]()
    let theme = theme()
    for count in [100, 1000, 10000] {
        let history = (0..<count).map { TranscriptBlock.paragraph("h/\($0)", "Message \($0) of \(count)") }
        let lines = (0..<count).map { "let number\($0) = \($0) // example" }
        let content = "## Result\n\n~~~swift\n" + lines.joined(separator: "\n")
        let renderer = TranscriptRenderer(
            history: history, reply: TranscriptBlock.markdown("r", source: content), theme: theme,
            libraryURL: library)
        if library != nil { #expect(renderer.hasHighlighter) }
        func frame(_ scene: String) throws -> TranscriptFrame {
            let frame = try renderer.render(size: CGSize(width: 680, height: 430), scale: 2, overscan: 60)
            let m = frame.metrics
            samples.append(Sample(count, scene, frame))
            #expect(m.indexedBlocks == count + 2)
            #expect(m.mountedBlocks <= 21 && m.retainedLines <= 32)
            #expect(m.shapedLines <= 32 && m.drawnLines <= 32)
            #expect(m.syntaxFailures == 0)
            print(
                "BOUNDS", scene, count, "blocks", m.mountedBlocks, "shaped", m.shapedLines, "drawn", m.drawnLines,
                "tokens", m.coloredSpans)
            return frame
        }
        let tail = try frame("follow")
        #expect(tail.following && tail.liveInk != nil)
        if library != nil { #expect(tail.metrics.coloredSpans > 15) }
        let middle = lines.prefix(count / 2).reduce(0) { $0 + $1.utf16.count + 1 }
        renderer.jump(TextPosition("r/1", middle))
        let fence = try frame("fence")
        #expect(!fence.following && fence.liveInk == nil && fence.metrics.mountedBlocks == 1)
        let line = try #require(fence.lines.first { $0.range.location == middle })
        let hit = try #require(fence.textPosition(at: CGPoint(x: line.rect.minX, y: line.rect.midY)))
        #expect(hit == TextPosition("r/1", middle))
        let selected = lines[(count / 2)...(count / 2 + 35)].joined(separator: "\n")
        let range = TranscriptSelection(hit, TextPosition("r/1", hit.offset + selected.utf16.count))
        renderer.selection = range
        let warm = try frame("selected")
        #expect(warm.metrics.shapedLines == 0 && warm.metrics.syntaxScans == 0)
        #expect(renderer.copy(range) == selected)
        renderer.jump(TextPosition("h/\(count/2)", 0))
        let text = try frame("history")
        #expect(text.metrics.mountedBlocks > 12 && text.metrics.syntaxScans == 0)
        #expect(renderer.copy(range) == selected)
        let anchor = renderer.anchor
        renderer.replaceReply(TranscriptBlock.markdown("r", source: content + "\n~~~\n\n**Finished**"))
        let changed = try renderer.render(size: text.viewport, overscan: 60)
        #expect(renderer.anchor == anchor && changed.liveInk == nil)
        #expect(renderer.copy(range) == selected && changed.metrics.shapedLines == 0)
        renderer.follow()
        let followed = try renderer.render(size: text.viewport, overscan: 60)
        #expect(followed.top + followed.viewport.height == followed.documentHeight)
        #expect(followed.liveInk != nil && followed.following)
    }
    if let path = ProcessInfo.processInfo.environment["LIL_CODE_VIEWPORT_REPORT"] {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(samples).write(to: URL(fileURLWithPath: path), options: .atomic)
    }
}

private struct TestAttachment: AttachmentRenderer {
    func height(for attachment: LilCodeTranscript.Attachment, width: CGFloat) -> CGFloat { 56 }
    func draw(
        _ attachment: LilCodeTranscript.Attachment, in context: CGContext, rect: CGRect, theme: TranscriptTheme
    ) {
        theme.drawLabel(attachment.fallback, in: context, rect: rect, color: theme.success)
    }
}

@Test @MainActor func mixedBlocksStayAnchoredWhenMediaArrives() throws {
    let history =
        [
            TranscriptBlock.tool(
                "parent", title: "Read",
                children: [
                    .tool(
                        "child", title: "Child",
                        children: [
                            .image("image", description: "Icon"),
                            .custom("result", attachment: Attachment(kind: "test", fallback: "Succeeded")),
                        ])
                ])
        ]
        + TranscriptBlock.markdown(
            "md",
            source:
                "> Read the **new** [documentation](https://example.com).\n\n- First\n- Second\n\n~~~swift\nlet next = \"🌊\"\n~~~"
        )
    let tail = (0..<75).map { TranscriptBlock.paragraph("s\($0)", "Continuing…") }
    let renderer = TranscriptRenderer(
        history: history, reply: tail, expanded: ["parent", "child"], theme: theme(),
        renderers: ["test": TestAttachment()], libraryURL: library)
    let size = CGSize(width: 640, height: 400)
    renderer.jump(TextPosition("parent", 0))
    let initial = try renderer.render(size: size)
    #expect(Set(initial.blocks.map(\.kind)) == [.markdown, .code, .tool, .custom, .image])
    #expect(initial.blocks.first { $0.id == "result" }?.rect.height == 56)
    renderer.jump(TextPosition("s4", 0))
    let before = try renderer.render(size: size)
    let anchor = renderer.anchor
    renderer.setImage(initial.image, for: "image")
    let after = try renderer.render(size: size)
    #expect(after.top > before.top && renderer.anchor == anchor)
    #expect(after.lines.first?.rect.minY ?? 0 > before.lines.first?.rect.minY ?? 0)
    renderer.toggle("parent")
    let collapsed = try renderer.render(size: size)
    #expect(collapsed.metrics.indexedBlocks == after.metrics.indexedBlocks - 3)
    #expect(renderer.anchor == anchor)
    renderer.jump(TextPosition("parent", 0))
    let onScreen = try renderer.render(size: size)
    #expect(!onScreen.blocks.contains { $0.id == "result" || $0.id == "image" || $0.id == "child" })
    renderer.toggle("parent")
    let restored = try renderer.render(size: size)
    #expect(restored.blocks.first { $0.id == "child" }?.expanded == true)
    #expect(restored.blocks.first { $0.id == "image" }?.rect.height == 120)
    #expect(restored.metrics.syntaxFailures == 0)
}

@Test @MainActor func singleLongWrappedBodyDoesNotShapeTheWholeReply() throws {
    let string = String(repeating: "Unicode 🌊 words and inline text. ", count: 10000)
    let renderer = TranscriptRenderer(history: [], reply: [.paragraph("p", string)], theme: theme())
    let size = CGSize(width: 560, height: 420)
    let frame = try renderer.render(size: size)
    #expect(frame.metrics.mountedBlocks == 1 && frame.metrics.retainedLines < 65)
    #expect(frame.lines.last.map { NSMaxRange($0.range) } == string.utf16.count)
    renderer.jump(TextPosition("p", string.utf16.count / 2))
    let midpoint = try renderer.render(size: size)
    #expect(midpoint.metrics.drawnLines < 32 && midpoint.metrics.shapedLines < 120)
    #expect(midpoint.lines.contains { NSLocationInRange(string.utf16.count / 2, $0.range) })
}

@Test @MainActor func tokenColorsSurviveTruncatedMultilingualFences() throws {
    guard let library else { return }
    let style = theme()
    let source = "~~~swift\nlet greeting = \"こんにちは 🌊\"\n// tail\nlet count = 42"
    let renderer = TranscriptRenderer(
        history: [], reply: TranscriptBlock.markdown("r", source: source), theme: style, libraryURL: library)
    let frame = try renderer.render(size: CGSize(width: 640, height: 360))
    #expect(frame.metrics.syntaxScans == 1 && frame.metrics.coloredSpans > 4)
    let mount = try #require(renderer.mounts["r/0"])
    let text = mount.row.node.plain as NSString
    let number = try #require(mount.tokens.first { text.substring(with: $0.range).contains("42") })
    #expect(style.color(for: number.name) == style.numeric)
    let visible = try #require(mount.pages[2]?.lines.first?.line)
    let runs = CTLineGetGlyphRuns(visible) as! [CTRun]
    let colors = runs.compactMap { (CTRunGetAttributes($0) as NSDictionary)[kCTForegroundColorAttributeName] }
    #expect(colors.contains { CFEqual($0 as CFTypeRef, style.numeric) })
    // Verify the chosen colors reached the bitmap, not just the attributed string.
    let data = try #require(frame.image.dataProvider?.data)
    let pixels = try #require(CFDataGetBytePtr(data))
    var blue = 0
    var pink = 0
    for y in 0..<frame.image.height {
        let row = pixels + y * frame.image.bytesPerRow
        for x in 0..<frame.image.width {
            let b = Int(row[4 * x])
            let r = Int(row[4 * x + 2])
            if b - r > 90 { blue += 1 }
            if r - b > 90 { pink += 1 }
        }
    }
    #expect(blue > 10 && pink > 10)
    renderer.replaceReply(TranscriptBlock.markdown("r", source: "~~~swift\nlet name = \"cat\"\n~~~"))
    let small = try renderer.render(size: frame.viewport)
    #expect(small.metrics.shapedLines == 1)
    #expect(renderer.mounts["r/0"]?.tokens.contains(where: { $0.name == number.name }) == false)
}
