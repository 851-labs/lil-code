import AppKit
import Darwin
import DependenciesTestSupport
import Testing

@testable import LilCodeClient

/// An opt-in offscreen replay. Times include native text editing and view
/// drawing, but exclude the display server, compositor and physical keyboard.
@MainActor
@Suite(.dependency(\.uuid, .incrementing))
struct ReplayTests {
    private func sampleMemory() -> String {
        var stats = malloc_statistics_t()
        malloc_zone_statistics(nil, &stats)
        var info = mach_task_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout.size(ofValue: info) / MemoryLayout<integer_t>.size)
        let status = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
            }
        }
        let rss = status == KERN_SUCCESS ? String(info.resident_size / (1024 * 1024)) + " MiB" : "unavailable"
        return "resident \(rss), \(stats.blocks_in_use) live allocations"
    }

    private func milliseconds(_ start: CFTimeInterval) -> Double {
        (CACurrentMediaTime() - start) * 1000
    }
    private func report(_ title: String, _ timings: [Double]) {
        let sorted = timings.sorted()
        let median = sorted[sorted.count / 2]
        let high = sorted[sorted.count * 95 / 100]
        print(String(format: "%@ median %.2f ms, p95 %.2f ms", title, median, high))
    }

    @Test(.enabled(if: ProcessInfo.processInfo.environment["LIL_CODE_PERF"] == "1"))
    func replayLargeConversation() async throws {
        _ = NSApplication.shared
        let client = ControlledClient()
        let code = String(repeating: MockClient.snippet + "\n", count: 8)
        let history = (0..<10000).map { i -> Entry in
            if i % 5 == 1 { return Entry(.code(file: "Example.swift", source: "// Sample \(i)\n" + code)) }
            if i % 5 == 2 { return Entry(.activity(summary: "Read \(i).swift", detail: "Output")) }
            return Entry(.reply("Item \(i) — " + String(repeating: "Example text. ", count: i % 15 + 1)))
        }
        let main = Conversation(project: "lil-code", title: "History", entries: history)
        client.history = [main]
        let model = ConversationModel(client: client)
        let root = Content(model: model)
        let window = makeWindow(content: root, size: CGSize(width: 1180, height: 800))
        let start = CACurrentMediaTime()
        model.perform(.select(main.id))
        root.layoutSubtreeIfNeeded()
        print(String(format: "Initial 10,000 rows %.2f ms", milliseconds(start)))
        for name in client.projects.prefix(3) {
            model.perform(.new(name))
            model.draft.text = "background"
            model.perform(.send)
        }
        model.perform(.select(main.id))
        model.draft.text = "foreground"
        model.perform(.send)
        let editor = root.composer.editor
        window.makeFirstResponder(editor)
        let capture = try #require(root.bitmapImageRepForCachingDisplay(in: root.bounds))
        root.cacheDisplay(in: root.bounds, to: capture)
        var typing = [Double]()
        var frames = [Double]()
        var scroll = [Double]()
        var peakRows = 0
        print("Before replay — " + sampleMemory())
        for i in 0..<72 {
            for output in client.streams { output.yield(.delta(" word-\(i)")) }
            await Task.yield()
            autoreleasepool {
                let start = CACurrentMediaTime()
                editor.insertText("x", replacementRange: editor.selectedRange())
                typing.append(milliseconds(start))
                let draw = CACurrentMediaTime()
                root.layoutSubtreeIfNeeded()
                root.cacheDisplay(in: root.bounds, to: capture)
                frames.append(milliseconds(draw))
                peakRows = max(peakRows, root.transcript.mountedCount)
            }
            try await Task.sleep(for: .milliseconds(2))
        }
        for i in 0..<60 {
            autoreleasepool {
                let start = CACurrentMediaTime()
                root.transcript.scroll.contentView.scroll(to: NSPoint(x: 0, y: 17000 + i * 96))
                root.layoutSubtreeIfNeeded()
                scroll.append(milliseconds(start))
                peakRows = max(peakRows, root.transcript.mountedCount)
            }
        }
        for output in client.streams { output.finish() }
        try await eventually { model.threads.allSatisfy { $0.phase == .idle } }
        #expect(
            model.threads.allSatisfy { $0.entries.last?.block == .reply((0..<72).map { " word-\($0)" }.joined()) })
        #expect(peakRows < 32)
        #expect(!root.transcript.follow)
        #expect(window.firstResponder === editor)
        #expect(editor.string.count == 72)
        #expect(!window.isVisible)
        report("Text insertion", typing)
        report("Offscreen display", frames)
        report("Scroll layout", scroll)
        print("After replay — " + sampleMemory() + ", peak mounted rows \(peakRows)")
    }
}
