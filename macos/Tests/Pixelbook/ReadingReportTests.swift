import Foundation
import Testing

@testable import Pixelbook

struct ReadingReportTests {
    private func frame(_ i: Int, _ y: Double, time: Double?, paint: Double?, blank: Bool = false) -> ReadingFrame {
        let start = Double(i) / 120
        return ReadingFrame(
            index: i, due: start, start: start, submitted: start + 0.0005, target: y, position: y,
            extent: 1000, column: 736, firstEntry: 1, mounted: 9, blank: blank, wrong: false, paint: paint,
            presented: time)
    }

    @Test func onlyPresentedChangesWithAPaintWitnessCount() throws {
        var result = ReadingResult(scenario: .chat, kind: .primary)
        let frames = [
            frame(0, 10, time: 0.008, paint: 0.002), frame(1, 10, time: 0.016, paint: 0.009),
            frame(2, 11, time: 0.024, paint: nil), frame(3, 12, time: 0.032, paint: 0.026),
            frame(4, 13, time: 0.032, paint: 0.033), frame(5, 14, time: nil, paint: 0.042, blank: true),
        ]
        result.motion("a", frames: frames, begin: 0, end: 0.1, initial: 0, hz: 120, expected: 12)
        #expect(result.values["aFrames"] == 2)
        #expect(result.values["aFPS"] == 20)
        #expect(result.values["aGapMax"] == 68)
        #expect(result.values["aMissing"] == 1)
        #expect(result.values["aSkipped"] == 6)
        #expect(result.values["aBlank"] == 1)
        #expect(!result.failures.isEmpty)
        #expect(!result.warnings.isEmpty)
        #expect(result.values["aGapP99"] == nil)
    }

    @Test func missingWindowEvidenceCannotPass() {
        var result = ReadingResult(scenario: .chat, kind: .primary)
        result.motion(
            "scrub", frames: [frame(0, 10, time: nil, paint: 0.002)], begin: 0, end: 0.01,
            initial: 0, hz: 120, expected: 1)
        #expect(result.status == "Invalid")
        #expect(result.values["scrubFPS"] == nil)
    }

    @Test func controlTimingStartsAtDispatchAndDoesNotRequireMovement() throws {
        var result = ReadingResult(scenario: .live, kind: .primary)
        let frames = (0..<120).map { i in
            let start = 10 + Double(i) / 120
            return ReadingFrame(
                index: i, due: start - 0.006, start: start, submitted: start + 0.001, target: 42,
                position: 42, extent: 1000, column: 736, firstEntry: 1, mounted: 1,
                blank: false, wrong: false, paint: start + 0.005, presented: start + 0.025)
        }
        result.motion(
            "control", frames: frames, begin: 10, end: 11, initial: 42, hz: 120, expected: 120, control: true)
        let signal = try #require(result.values["controlSignalP95"])
        let full = try #require(result.values["controlLatencyP95"])
        #expect(abs(signal - 25) < 0.01)
        #expect(abs(full - 31) < 0.01)
        #expect(result.failures.isEmpty)
    }

    @Test func savedTraceKeepsTheIntervalIncludingTheFinalStall() throws {
        var trace = ReadingTrace()
        trace.intervals["scrub"] = .init(begin: 3, end: 5, initial: 20, expected: 240)
        let data = try JSONEncoder().encode(trace)
        let saved = try JSONDecoder().decode(ReadingTrace.self, from: data)
        let interval = try #require(saved.intervals["scrub"])
        #expect(interval.end - interval.begin == 2)
        #expect(interval.expected == 240)
        #expect(interval.initial == 20)
    }

    @Test func tailIsComputedOnlyWhenEnoughSamplesExist() {
        var result = ReadingResult(scenario: .history, kind: .primary)
        result.record("cold", [4, 2, 3])
        result.record("resize", (1...100).map(Double.init))
        result.record("scrub", (1...1000).map(Double.init))
        #expect(result.values["coldMedian"] == 3)
        #expect(result.values["coldP95"] == nil)
        #expect(result.values["resizeP95"] == 95)
        #expect(result.values["resizeP99"] == nil)
        #expect(result.values["scrubP99"] == 990)
    }

    @Test func confirmOnlyRepeatedChangesLargerThanNoise() throws {
        let noise = Array(repeating: (101.0, 100.0), count: 9) + [(121, 100)]
        let pairs = Array(repeating: (106.0, 100.0), count: 8) + [(99, 100), (98, 100)]
        let result = try #require(ReadingComparison(pairs: pairs, noise: noise, fps: false))
        #expect(result.confirmed)
        #expect(ReadingComparison(pairs: Array(pairs.prefix(5)), noise: noise, fps: false)?.confirmed == false)
        #expect(ReadingComparison(pairs: pairs, noise: pairs, fps: false)?.flagged == false)
        #expect(ReadingComparison(pairs: pairs, noise: [], fps: false)?.confirmed == false)
        #expect(ReadingComparison(pairs: [(1, 0)], noise: noise, fps: false) == nil)
        #expect(ReadingComparison(pairs: [(109, 119)], noise: [], fps: true)?.change == 10)
    }

    @Test func commandLineKeepsQuickAndReferenceSeparate() throws {
        let options = try ReadingOptions.parse(["--transcript", "baseline", "--case", "mixed", "--repeat", "2"])
        #expect(options.rounds == 2)
        #expect(options.mode.visits(.mixed) == [.primary, .delayed200, .delayed1000, .reopen])
        #expect(ReadingMode.quick.visits(.mixed) == [.primary])
        #expect(ReadingMode.memory.visits(.code) == [.retention])
        #expect(throws: ReadingError.self) {
            try ReadingOptions.parse(["--transcript", "memory", "--case", "live"])
        }
        #expect(throws: ReadingError.self) {
            try ReadingOptions.parse(["--transcript", "baseline", "--repeat", "0"])
        }
    }
}
