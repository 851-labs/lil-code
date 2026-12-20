import AppKit
import Testing

@testable import LilCodeClient
@testable import Pixelbook

@MainActor struct ReadingPageTests {
    @Test func catalogAndControlsFitBothSizes() throws {
        _ = NSApplication.shared
        #expect(Catalog.path("benchmarks").map(\.id) == ["Conversation", "transcript", "benchmarks"])
        let page = BenchmarksPage(
            root: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
        #expect(page.table.rows == ReadingCase.quick)
        let controls = page.subviews.compactMap { $0 as? NSControl }
        for width: CGFloat in [400, 772] {
            page.frame = CGRect(x: 0, y: 0, width: width, height: page.height(width))
            page.layoutSubtreeIfNeeded()
            let rect = page.table.frame
            for control in controls where !control.isHidden {
                #expect(page.bounds.contains(control.frame))
                #expect(!rect.intersects(control.frame))
            }
            for popup in controls.compactMap({ $0 as? NSPopUpButton }) {
                for button in controls.compactMap({ $0 as? NSButton }) where !(button is NSPopUpButton) {
                    #expect(!button.frame.intersects(popup.frame))
                }
            }
        }
    }

    @Test func savedHistorySeparatesIncompatibleRuns() throws {
        _ = NSApplication.shared
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let executable = try #require(Bundle.main.executableURL)
        let build = try ReadingBuild(executable: executable, revision: "a123457")
        let env = try ReadingEnvironment.current()
        func report(_ number: Int, hash: String) throws -> ReadingArchive {
            let dir = root.appendingPathComponent("sample\(number)")
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: false)
            var record = ReadingResult(scenario: .code, kind: .primary)
            record.values["scrubFPS"] = Double(number)
            record.values["scrubSent"] = 500
            record.values["scrubGapCount"] = 485
            record.values["scrubWrong"] = 1
            record.values["resizeSent"] = 32
            record.values["resizeLatencyMax"] = 294.0
            var run = ReadingArchive(
                version: ReadingArchive.format, id: dir.lastPathComponent,
                date: Date(timeIntervalSince1970: Double(number)), mode: .baseline, environment: env,
                builds: [build])
            run.records = [ReadingRecord(build: 0, round: 1, hash: hash, folder: "fixture", result: record)]
            run.complete = true
            try run.save(to: dir)
            return run
        }
        let old = try report(90, hash: "changed")
        let previous = try report(95, hash: "stable")
        let current = try report(117, hash: "stable")
        let history = ReadingArchive.recent(in: root)
        #expect(history.count == 3)
        #expect(!current.compatible(with: old, .code))
        #expect(current.compatible(with: previous, .code))
        let details = ReadingDetails(
            scenario: .code, kind: .primary, run: current, history: history, pinned: previous.id)
        #expect(details.timeline("scrubFPS").contains("95.0 → 117.0"))
        #expect(!details.timeline("scrubFPS").contains("90.0"))
        #expect(details.summary.contains("1 wrong in 500 checks"))
        #expect(details.summary.contains("Too few gaps"))
        #expect(details.summary.contains("worst 294.0 ms"))
        let page = BenchmarksPage(root: root)
        #expect(page.table.selected == .code)
        #expect(page.table.archive?.id == current.id)
        let csv = try String(contentsOf: root.appendingPathComponent(current.id + "/summary.csv"), encoding: .utf8)
        #expect(csv.contains("scrubFPS") && csv.contains("117.0000"))
    }
}
