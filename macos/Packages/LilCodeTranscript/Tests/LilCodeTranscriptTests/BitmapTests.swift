import AppKit
import Testing

@testable import LilCodeTranscript

private final class Buffer: TranscriptBitmapStorage, @unchecked Sendable {
    let pixels: UnsafeMutableRawBufferPointer
    init(count: Int) { pixels = .allocate(byteCount: count, alignment: 256) }
    deinit { pixels.deallocate() }
}

@MainActor @Test func sharedBackingFollowsImageLifetimeAndRefusesShortBuffers() throws {
    _ = NSApplication.shared
    let renderer = TranscriptRenderer(
        history: [], reply: [.paragraph("a", "Read this text")],
        theme: TranscriptTheme(appearance: NSAppearance(named: .darkAqua)!))
    let size = CGSize(width: 331, height: 160)
    weak var retained: Buffer?
    var image: CGImage? = try autoreleasepool {
        try renderer.render(size: size) { _, h, stride in
            let value = Buffer(count: h * stride)
            retained = value
            return value
        }.image
    }
    try autoreleasepool {
        let snapshot = try #require(image)
        let store = try #require(retained)
        #expect(snapshot.bytesPerRow * snapshot.height == store.pixels.count)
        let data = try #require(snapshot.dataProvider?.data)
        let start = try #require(CFDataGetBytePtr(data))
        #expect(memcmp(start, store.pixels.baseAddress!, store.pixels.count) == 0)
    }
    image = nil
    #expect(retained == nil)
    #expect(throws: RenderError.bitmapUnavailable) {
        try renderer.render(size: size) { _, height, row in Buffer(count: height * row - 1) }
    }
}

private func samePixels(_ lhs: CGImage, _ rhs: CGImage) -> Bool {
    guard lhs.width == rhs.width, lhs.height == rhs.height,
        let a = lhs.dataProvider?.data, let b = rhs.dataProvider?.data,
        let first = CFDataGetBytePtr(a), let second = CFDataGetBytePtr(b)
    else { return false }
    return withExtendedLifetime((a, b)) {
        (0..<lhs.height).allSatisfy {
            memcmp(first + $0 * lhs.bytesPerRow, second + $0 * rhs.bytesPerRow, lhs.width * 4) == 0
        }
    }
}

@MainActor @Test func reusedTextIsPixelAndCaretIdenticalWhileScrollingAndEditing() throws {
    _ = NSApplication.shared
    let theme = TranscriptTheme(appearance: NSAppearance(named: .darkAqua)!)
    let history = (0..<25).map { TranscriptBlock.paragraph("h\($0)", "Before \($0)") }
    func make() -> TranscriptRenderer {
        TranscriptRenderer(history: history, reply: [], theme: theme)
    }
    let renderer = make()
    let control = make()
    control.cachesEnabled = false
    let code = "~~~swift\nlet a = 42\nlet emoji = \"🌈\"\n~~~\n\n"
    let extra = "A line with **bold** letters and e\u{301}.\n\n"
    var prior: TranscriptFrame?
    var size = CGSize(width: 357, height: 320)
    var scale: CGFloat = 2
    func check(_ reuse: Bool, line: Int = #line) throws {
        let a = try renderer.render(size: size, scale: scale, overscan: 40) { _, h, row in Buffer(count: h * row) }
        let b = try control.render(size: size, scale: scale, overscan: 40) { _, h, row in Buffer(count: h * row) }
        withExtendedLifetime(prior) {}
        #expect((a.metrics.reusedTextBlocks > 0) == reuse, "line \(line)")
        #expect(b.metrics.reusedTextBlocks == 0)
        #expect(a.top == b.top && a.liveInk == b.liveInk && a.origin == b.origin, "line \(line)")
        #expect(samePixels(a.image, b.image), "line \(line)")
        #expect(a.blocks.map(\.rect) == b.blocks.map(\.rect))
        #expect(a.lines.map(\.range) == b.lines.map(\.range))
        #expect(a.lines.map(\.text) == b.lines.map(\.text))
        for item in b.lines {
            let point = CGPoint(x: item.rect.midX, y: item.rect.midY)
            #expect(a.textPosition(at: point) == b.textPosition(at: point))
        }
        prior = a
    }

    func revise(_ source: String) {
        for r in [renderer, control] { r.replaceMarkdownReply("live", source: source) }
    }
    revise(code + extra)
    try check(false)
    try check(true)
    revise(code + extra + "More text")
    try check(true)
    revise(code + extra + "More text\n\n~~~rust\nlet b = 2")
    try check(true)
    for r in [renderer, control] { r.scroll(by: -33) }
    try check(true)
    for r in [renderer, control] {
        r.selection = TranscriptSelection(TextPosition("live/0", 1), TextPosition("live/1", 5))
    }
    try check(false)
    for r in [renderer, control] { r.selection = nil }
    try check(false)
    try check(true)
    scale = 1
    try check(false)
    try check(true)
    size.width += 15
    try check(false)
    try check(true)
    for r in [renderer, control] { r.updateTheme(TranscriptTheme(appearance: NSAppearance(named: .aqua)!)) }
    try check(false)
    try check(true)
    prior = nil
    try check(false)
}
