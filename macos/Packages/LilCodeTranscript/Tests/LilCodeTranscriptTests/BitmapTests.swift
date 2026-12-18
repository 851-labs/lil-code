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
