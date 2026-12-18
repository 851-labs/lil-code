import AppKit
import QuartzCore

struct BenchmarkOptions: Codable, Sendable {
    let agents: Int
    let duration: Int
    let warmup: Int
    let caching: Bool
    let smoke: Bool

    var ticks: Int { (duration + warmup) * LocalStream.rate }
    var edits: Int { (duration + warmup) * BenchmarkInput.rate }

    static func parse(_ arguments: [String]) throws -> (Self, URL) {
        var items = arguments.makeIterator()
        guard items.next() == "--benchmark", let path = items.next(), !path.hasPrefix("-"),
            URL(fileURLWithPath: path).pathExtension.lowercased() == "json"
        else { throw BenchmarkError.usage }
        var count = 500
        var seconds = 60
        var warmup = 5
        var caching = true
        var smoke = false
        while let key = items.next() {
            switch key {
            case "--agents":
                guard let item = items.next(), let value = Int(item), [1, 5, 500].contains(value) else {
                    throw BenchmarkError.usage
                }
                count = value
            case "--duration":
                guard let item = items.next(), let value = Int(item), (60...240).contains(value) else {
                    throw BenchmarkError.usage
                }
                seconds = value
            case "--warmup":
                guard let item = items.next(), let value = Int(item), (3...30).contains(value) else {
                    throw BenchmarkError.usage
                }
                warmup = value
            case "--no-cache": caching = false
            case "--smoke": smoke = true
            default: throw BenchmarkError.usage
            }
        }
        let options = Self(
            agents: count, duration: smoke ? 5 : seconds, warmup: smoke ? 1 : warmup, caching: caching,
            smoke: smoke)
        return (options, URL(fileURLWithPath: path))
    }
}

enum BenchmarkError: String, Error {
    case usage =
        "Usage: --benchmark output.json [--agents 1|5|500] [--duration 60...240] [--warmup 3...30] [--no-cache] [--smoke]"
    case missingDisplay = "Unable to find an attached display."
    case missingRune = "Native Rune is required for timing. Use Scripts/build-app lil-code-playground."
    case missingPanel = "The transcript did not become visible."
    case missingIcon = "The local sample image did not load."
    case unsafeInput = "Could not isolate the benchmark editor."
    case outputExists = "Choose a new output path. The requested file already exists."
    case failedValidation = "The workload did not validate. See the saved report."
}

struct InputRecord: Codable, Sendable {
    let sequence: Int
    let due: Double
    let began: Double
    let edited: Double
    let actualUTF16: Int
    let matched: Bool
}

/// An independent 8 Hz clock drives the *same* NSTextView as the gallery.
/// This tests the real text system, delegate, draft model, wrapping and undo.
/// It never posts an event, activates the app or accesses another window.
@MainActor final class BenchmarkInput {
    nonisolated static let rate = 8
    private let view: StressScene
    private let panel: NSPanel
    private var timer: DispatchSourceTimer?
    private let text = Array("Keep the cursor in place while 500 streams continue. Verify the sample 🌊 and 文字. ")
    private(set) var expected = ""
    private(set) var records = [InputRecord]()
    private(set) var rejected = false

    init(view: StressScene, panel: NSPanel) {
        self.view = view
        self.panel = panel
    }

    var isolated: Bool {
        view.window === panel && panel.contentView === view && panel.ignoresMouseEvents
            && view.composer.editor.window === panel && !NSApp.isActive && !panel.isKeyWindow
    }

    func start(at origin: Double, count: Int) throws {
        guard isolated, view.composer.editor.string.isEmpty, view.composer.draft().isEmpty else {
            print(
                "Isolated window", view.window === panel && panel.contentView === view,
                "ignores clicks", panel.ignoresMouseEvents, "owns editor", view.composer.editor.window === panel,
                "active", NSApp.isActive, "key", panel.isKeyWindow, "empty",
                view.composer.editor.string.isEmpty && view.composer.draft().isEmpty)
            throw BenchmarkError.unsafeInput
        }
        records.reserveCapacity(count)
        let interval = 1.0 / Double(Self.rate)
        let timer = DispatchSource.makeTimerSource(queue: .main)
        self.timer = timer
        timer.setEventHandler { [weak self] in self?.edit(origin: origin, interval: interval, count: count) }
        timer.schedule(
            deadline: .now() + max(0, origin - CACurrentMediaTime() + interval), repeating: interval,
            leeway: .milliseconds(1))
        timer.resume()
    }

    private func edit(origin: Double, interval: Double, count: Int) {
        guard isolated else {
            rejected = true
            stop()
            return
        }
        let due = min(count, Int((CACurrentMediaTime() - origin + 0.001) / interval))
        while records.count < due {
            let i = records.count
            let value = String(text[i % text.count])
            let editor = view.composer.editor
            let began = CACurrentMediaTime()
            editor.insertText(value, replacementRange: editor.selectedRange())
            let edited = CACurrentMediaTime()
            expected.append(value)
            let actual = editor.string
            records.append(
                InputRecord(
                    sequence: i + 1, due: origin + Double(i + 1) * interval, began: began, edited: edited,
                    actualUTF16: actual.utf16.count,
                    matched: actual == expected && view.composer.draft() == expected))
        }
        if records.count >= count { stop() }
    }

    func stop() {
        timer?.cancel()
        timer = nil
    }
}

struct MainWork: Codable, Sendable {
    let start: Double
    let finish: Double
    var ms: Double { (finish - start) * 1000 }
}

struct MemoryReading: Codable, Sendable {
    let time: Double
    let footprintBytes: UInt64
    let residentBytes: UInt64

    static func current() -> Self {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.stride)
        let status = withUnsafeMutablePointer(to: &info) { data in
            data.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        return Self(
            time: CACurrentMediaTime(), footprintBytes: status == KERN_SUCCESS ? info.phys_footprint : 0,
            residentBytes: status == KERN_SUCCESS ? info.resident_size : 0)
    }
}
