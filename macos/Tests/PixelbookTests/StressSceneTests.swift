import AppKit
import LilCodeClient
import LilCodeTranscript
import Testing

@testable import Pixelbook

private enum SceneError: Error { case timedOut(line: Int) }
@MainActor private func awaitScene(line: Int = #line, _ condition: () -> Bool) async throws {
    for _ in 0..<240 {
        if condition() { return }
        try await Task.sleep(for: .milliseconds(12))
    }
    throw SceneError.timedOut(line: line)
}

@MainActor @Test func stressSceneKeepsComposerAndDisclosureState() async throws {
    _ = NSApplication.shared
    let (window, gallery) = galleryWindow(size: CGSize(width: 1220, height: 870), story: .stress)
    defer {
        gallery.stage.clear()
        window.close()
    }
    let scene = try #require(gallery.stage.sections.first?.example.view as? StressScene)
    try await awaitScene { scene.canvas.prepared?.imageLoaded == true }
    let canvas = scene.canvas
    let editor = scene.composer.editor
    #expect(scene.agents == 500 && window.makeFirstResponder(editor))
    editor.insertText("Test this draft", replacementRange: editor.selectedRange())
    let block = try #require(canvas.prepared?.frame.blocks.first { $0.id == "preview" })
    canvas.begin(at: CGPoint(x: block.rect.midX, y: block.rect.midY - canvas.top))
    try await awaitScene { canvas.prepared?.frame.blocks.contains { $0.kind == .image } == false }
    #expect(window.firstResponder === editor && scene.composer.draft() == "Test this draft")
    scene.startButton.performClick(nil)
    try await awaitScene { (canvas.prepared?.revision ?? 0) >= 4 }
    #expect(window.firstResponder === editor && scene.running)
    scene.destinations.selectedSegment = 1
    #expect(scene.destinations.sendAction(scene.destinations.action, to: scene.destinations.target))
    try await awaitScene { canvas.prepared?.frame.blocks.first?.id == "fixture/1" }
    let detached = canvas.top
    let prior = try #require(canvas.prepared?.revision)
    try await awaitScene { (canvas.prepared?.revision ?? 0) > prior + 2 }
    #expect(canvas.top == detached && canvas.prepared?.frame.liveInk == nil)
    #expect(window.firstResponder === editor)
    let line = try #require(canvas.prepared?.frame.lines.first { $0.rect.minY > detached })
    canvas.begin(at: CGPoint(x: line.rect.minX, y: line.rect.midY - detached))
    canvas.extend(to: CGPoint(x: line.rect.maxX, y: line.rect.midY - detached))
    let selected = try #require(canvas.selection)
    let pipeline = try #require(canvas.pipeline)
    let copy = await withCheckedContinuation { item in pipeline.copy(selected) { item.resume(returning: $0) } }
    #expect(copy == line.text)
    scene.destinations.selectedSegment = 2
    #expect(scene.destinations.sendAction(scene.destinations.action, to: scene.destinations.target))
    try await awaitScene { canvas.prepared?.frame.following == true }
    #expect(canvas.prepared?.frame.blocks.contains { $0.kind == .image } == false)
    scene.startButton.performClick(nil)
    #expect(!scene.running)
    scene.cacheSwitch.state = .off
    #expect(scene.cacheSwitch.sendAction(scene.cacheSwitch.action, to: scene.cacheSwitch.target))
    let generation = scene.generation
    scene.resetButton.performClick(nil)
    try await awaitScene { scene.generation != generation && canvas.prepared?.revision == 0 }
    #expect(editor === scene.composer.editor && editor.string == "Test this draft")
    #expect(scene.composer.draft() == editor.string)
    scene.startButton.performClick(nil)
    gallery.choose(.composer)
    #expect(scene.source == nil && scene.pipeline == nil && !scene.running)
    #expect(!window.isVisible)
}

@MainActor @Test func stressPageHasOnlyOneActiveStreamCount() throws {
    _ = NSApplication.shared
    let (window, gallery) = galleryWindow(size: CGSize(width: 820, height: 550), story: .stress)
    defer {
        gallery.stage.clear()
        window.close()
    }
    let stage = gallery.stage
    let scene = try #require(stage.sections.first?.example.view as? StressScene)
    #expect(scene.agents == 500)
    #expect(stage.streams.segmentCount == 3)
    let editor = scene.composer.editor
    #expect(window.makeFirstResponder(editor))
    editor.insertText("Local draft", replacementRange: editor.selectedRange())
    gallery.choose(.stress)
    #expect(stage.sections.first?.example.view === scene)
    try #require(stage.sections.first?.resetButton).invoke()
    #expect(scene.composer.editor === editor && scene.composer.draft() == "Local draft")
    for (index, count) in [(1, 5), (2, 1), (0, 500)] {
        let worker = scene.pipeline
        let source = scene.source
        let generation = scene.generation
        stage.streams.selectedSegment = index
        #expect(stage.streams.sendAction(stage.streams.action, to: stage.streams.target))
        #expect(scene.pipeline !== worker && scene.source !== source && !scene.running)
        #expect(scene.generation > generation && scene.composer.editor === editor)
        #expect(scene.composer.draft() == "Local draft" && window.firstResponder === editor)
        #expect(stage.sections.count == 1)
        #expect(stage.sections.first?.example.view === scene)
        #expect(scene.agents == count && scene.source?.audit(ticks: 0, rendered: "").agents == count)
        #expect(scene.visibleRect.contains(scene.bounds))
    }
    gallery.choose(.buttons)
    #expect(stage.streams.isHidden && scene.pipeline == nil)
}
