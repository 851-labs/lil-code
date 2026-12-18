import AppKit
import LilCode
import LilCodeTranscript
import QuartzCore
import Testing

@testable import LilCodePlayground

@MainActor private func testPipeline() -> TranscriptPipeline {
    _ = NSApplication.shared
    let theme = TranscriptTheme(appearance: NSAppearance(named: .darkAqua)!)
    let url = ProcessInfo.processInfo.environment["RUNE_LIBRARY"].map { URL(fileURLWithPath: $0) }
    let pipeline = TranscriptPipeline(theme: theme, libraryURL: url, available: {})
    pipeline.resize(RenderSettings(size: CGSize(width: 700, height: 476), scale: 2, overscan: 92, caching: true))
    return pipeline
}

private func waitForFrame(_ pipeline: TranscriptPipeline, revision: Int = 0) async throws -> PreparedTranscript {
    for _ in 0..<250 {
        if let result = pipeline.take(), result.revision >= revision { return result }
        try await Task.sleep(for: .milliseconds(10))
    }
    throw CocoaError(.fileReadUnknown)
}

@Test @MainActor func pendingRevisionsCoalesceWithoutLosingInput() async throws {
    let pipeline = testPipeline()
    defer { pipeline.stop() }
    var source = LocalStream(id: 0)
    for revision in 1...200 {
        source.receive()
        let now = CACurrentMediaTime()
        let receipt = StreamReceipt(revision: revision, scheduled: now, began: now, received: now)
        pipeline.submit(ReplyRevision(receipt: receipt, source: String(decoding: source.bytes, as: UTF8.self)))
    }
    pipeline.submit(
        ReplyRevision(receipt: StreamReceipt(revision: 1, scheduled: 0, began: 0, received: 0), source: "old"))
    let final = try await waitForFrame(pipeline, revision: 200)
    #expect(final.frame.following && final.frame.liveInk != nil)
    #expect(final.frame.metrics.indexedBlocks > 10_000)
    #expect(final.frame.metrics.mountedBlocks < 40)
    let (audit, text) = pipeline.audit()
    #expect(audit.highWaterRevisions == 1 && audit.coalesced > 0)
    #expect(audit.stale == 1 && audit.renderErrors == 0)
    #expect(text.utf8.elementsEqual(source.bytes))
    if ProcessInfo.processInfo.environment["RUNE_LIBRARY"] != nil { #expect(final.nativeSyntax) }
}

@Test @MainActor func mixedTranscriptRecyclesAndRestoresItsOwnSelection() async throws {
    let pipeline = testPipeline()
    defer { pipeline.stop() }
    let preview = try await waitForFrame(pipeline)
    #expect(Set(preview.frame.blocks.map(\.kind)).isSuperset(of: [.tool, .custom, .image, .markdown, .code]))
    pipeline.perform(.toggle("preview"))
    let closed = try await waitForFrame(pipeline)
    #expect(!closed.frame.blocks.contains { $0.kind == .image })
    pipeline.perform(.jump(MixedTranscript.middleOfFence))
    let large = try await waitForFrame(pipeline)
    #expect(large.frame.metrics.mountedBlocks == 1 && large.frame.lines.count < 40)
    let start = MixedTranscript.middleOfFence
    let end = TextPosition(start.id, start.offset + MixedTranscript.fenceLine(5000).utf16.count)
    let selection = TranscriptSelection(start, end)
    pipeline.perform(.select(selection))
    pipeline.perform(.jump(TextPosition("log/0", 0)))
    let history = try await waitForFrame(pipeline)
    #expect(history.frame.top == 0 && history.frame.liveInk == nil)
    let copied = await withCheckedContinuation { item in pipeline.copy(selection) { item.resume(returning: $0) } }
    #expect(copied == MixedTranscript.fenceLine(5000))
    pipeline.perform(.follow)
    let restored = try await waitForFrame(pipeline)
    #expect(restored.frame.following && !restored.frame.blocks.contains { $0.kind == .image })
    pipeline.perform(.toggle("preview"))
    let opened = try await waitForFrame(pipeline)
    #expect(opened.frame.blocks.contains { $0.kind == .image })
}

@Test @MainActor func twoRealEditorsNeverShareDrafts() throws {
    _ = NSApplication.shared
    let a = ComponentStory.composerExample()
    let b = ComponentStory.composerExample()
    defer {
        a.sample.stop()
        b.sample.stop()
    }
    a.editor.insertText("a 🌊", replacementRange: a.editor.selectedRange())
    b.editor.insertText("b", replacementRange: b.editor.selectedRange())
    #expect(a.draft() == "a 🌊" && b.draft() == "b")
}
