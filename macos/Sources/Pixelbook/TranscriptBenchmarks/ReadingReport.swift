import Foundation

/// Each series has its own wall-clock interval. All times use CACurrentMediaTime
/// in seconds across the launching process, display link and presentation handler.
struct ReadingFrame: Codable, Sendable {
    let index: Int
    let due: Double
    let start: Double
    let submitted: Double
    let target: Double
    var position: Double
    let extent: Double
    let column: Double
    let firstEntry: Int?
    let mounted: Int
    let blank: Bool
    let wrong: Bool
    var paint: Double?
    var presented: Double?
}

struct ReadingTrace: Codable, Sendable {
    struct Interval: Codable, Sendable {
        let begin: Double
        let end: Double
        let initial: Double
        let expected: Int
    }
    var intervals = [String: Interval]()
    var phases = [String: [ReadingFrame]]()
    var events = [ReadingEvent]()
    var presentations = [Int: Double]()
    var memory = [MemoryReading]()
}

struct ReadingEvent: Codable, Sendable {
    let name: String
    let index: Int
    let due: Double
    let sent: Double
    let frame: Int?
}

enum VisitKind: String, Codable, Sendable {
    case primary, delayed200, delayed1000, reopen, retention, verify
}

struct ReadingResult: Codable, Sendable {
    let scenario: ReadingCase
    let kind: VisitKind
    var values = [String: Double]()
    var failures = [String]()
    var warnings = [String]()
    var invalid = [String]()

    mutating func record(_ key: String, _ samples: [Double]) {
        guard !samples.isEmpty else { return }
        let sorted = samples.sorted()
        values[key + "Count"] = Double(samples.count)
        values[key + "Max"] = sorted.last
        values[key + "Median"] = sorted.median
        if samples.count >= 100 { values[key + "P95"] = sorted[Int(ceil(0.95 * Double(sorted.count))) - 1] }
        if samples.count >= 1000 { values[key + "P99"] = sorted[Int(ceil(0.99 * Double(sorted.count))) - 1] }
    }

    /// A marker may arrive twice at the same refresh or without an AppKit draw.
    /// Neither counts as two visible movements. Never substitute the display clock.
    mutating func motion(
        _ name: String, frames: [ReadingFrame], begin: Double, end: Double,
        initial: Double, hz: Int, expected: Int, control: Bool = false
    ) {
        let sent = Double(frames.count)
        values[name + "Sent"] = sent
        values[name + "Skipped"] = max(0, Double(expected) - sent)
        let blank = frames.filter(\.blank).count
        let wrong = frames.filter(\.wrong).count
        values[name + "Blank"] = Double(blank)
        values[name + "Wrong"] = Double(wrong)
        if blank > 0 || wrong > 0 { failures.append("\(name) had \(blank) blank and \(wrong) incorrect samples") }
        record(name + "Work", frames.map { ($0.submitted - $0.start) * 1000 })
        values[name + "MaxMounted"] = frames.map { Double($0.mounted) }.max()
        let missing = frames.filter { ($0.presented ?? 0) <= 0 }.count
        values[name + "Missing"] = Double(missing)
        values[name + "Unpainted"] = Double(frames.filter { $0.paint == nil }.count)
        var accepted = [ReadingFrame]()
        var previous = initial
        var last = begin
        for frame in frames {
            guard let time = frame.presented, time > last, let paint = frame.paint, paint <= time,
                control || abs(frame.position - previous) > 0.01
            else { continue }
            last = time
            previous = frame.position
            accepted.append(frame)
        }
        values[name + "Frames"] = Double(accepted.count)
        guard !frames.isEmpty else {
            failures.append("No \(name) samples")
            return
        }
        guard missing < frames.count else {
            invalid.append("No window presentations for \(name)")
            return
        }
        guard !accepted.isEmpty else {
            failures.append("No visible \(name) movement")
            return
        }
        let finish = max(end, last)
        let times = [begin] + accepted.compactMap(\.presented)
        var gaps = zip(times, times.dropFirst()).map { ($1 - $0) * 1000 }
        if times.count > 2 {
            let steady = Double(times.count - 2) / (last - times[1])
            values[name + "SteadyFPS"] = steady
            values[name + "MovingGapMax"] = gaps.dropFirst().max()
        }
        if finish > last { gaps.append((finish - last) * 1000) }
        record(name + "Gap", gaps)
        record(name + "Latency", accepted.compactMap { f in f.presented.map { ($0 - f.due) * 1000 } })
        if control {
            record("controlSignal", accepted.compactMap { f in f.presented.map { ($0 - f.start) * 1000 } })
        }
        let missed = gaps.reduce(0) { $0 + max(0, Int(($1 * Double(hz) / 1000).rounded()) - 1) }
        let worst = gaps.indices.max { gaps[$0] < gaps[$1] } ?? 0
        values[name + "WorstAt"] = (times[worst] - begin) * 1000
        values[name + "WorstPosition"] = worst == 0 ? initial : accepted[worst - 1].position
        values[name + "Missed"] = Double(missed)
        values[name + "MissRate"] = Double(missed) / Double(missed + accepted.count)
        values[name + "First"] = gaps.first
        values[name + "FPS"] = Double(accepted.count) / (finish - begin)
        if gaps.dropFirst().contains(where: { $0 > 25 }) || (name == "first" && gaps[0] > 25) {
            warnings.append("\(name) paused for more than 25 ms")
        }
        if missing > 0 { warnings.append("\(name) had \(missing) missing marker receipts") }
    }
}

extension Array where Element == Double {
    var median: Double? {
        guard !isEmpty else { return nil }
        let ordered = sorted()
        return (ordered[(count - 1) / 2] + ordered[count / 2]) / 2
    }
}
