import Foundation
import Testing

/// All durations in milliseconds. Never substitute an action callback or a
/// missing presentation for a frame shown to the user.
struct FrameDistribution: Codable {
    static let budget = 1_000.0 / 120.0
    let count: Int
    let missing: Int
    let overBudget: Int
    let first: Double?
    let median: Double?
    let p95: Double?
    let p99: Double?
    let worst: Double?

    init(_ observations: [Double?]) {
        let valid = observations.map { value -> Double? in
            guard let value, value.isFinite, value >= 0 else { return nil }
            return value
        }
        let sorted = valid.compactMap { $0 }.sorted()
        func rank(_ p: Double) -> Double? {
            guard !sorted.isEmpty else { return nil }
            return sorted[Int(ceil(p * Double(sorted.count))) - 1]
        }
        count = valid.count
        missing = valid.count - sorted.count
        overBudget = sorted.filter { $0 > Self.budget }.count
        first = valid.first ?? nil
        median = rank(0.5)
        p95 = rank(0.95)
        p99 = rank(0.99)
        worst = sorted.last
    }
}

struct InteractionSample: Codable {
    let action: String
    let startMS: Double
    let dispatch: Double
    let layout: Double
    let feedbackReady: Double?
    let paint: Double?
    let presented: Double?
}

struct InteractionSummary: Codable {
    let dispatch: FrameDistribution
    let layout: FrameDistribution
    let feedbackReady: FrameDistribution
    let paint: FrameDistribution
    let presented: FrameDistribution

    init(_ samples: [InteractionSample]) {
        dispatch = FrameDistribution(samples.map(\.dispatch))
        layout = FrameDistribution(samples.map(\.layout))
        feedbackReady = FrameDistribution(samples.map(\.feedbackReady))
        paint = FrameDistribution(samples.map(\.paint))
        presented = FrameDistribution(samples.map(\.presented))
    }
}

struct InteractionReport: Codable {
    let budgetMS: Double
    let burst: Bool
    let chip: String
    let os: String
    let revision: String
    let screenHz: Int
    let scale: Double
    let frameIntervals: FrameDistribution
    let occluded: Bool
    let hot: Bool
    let reduceMotion: Bool
    let agents: Int
    let rounds: Int
    let eventsPerSecondPerAgent: Int
    let bytesPerEvent: Int
    let ticksPerAgent: Int
    let bytesChecked: Int
    let streamDelay: FrameDistribution
    let surfaces: [String: FrameDistribution]
    let observations: [String: [Double?]]
    let groups: [String: InteractionSummary]
    let samples: [InteractionSample]

    func save(to location: URL) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .prettyPrinted]
        try encoder.encode(self).write(to: location, options: .withoutOverwriting)
    }
}

@Test func interactionMetricsKeepColdMissesAndUnobservedFrames() {
    let values = FrameDistribution([nil, 1, 7, 8, 10, .infinity, -1, FrameDistribution.budget])
    #expect(values.count == 8 && values.missing == 3 && values.overBudget == 1)
    #expect(values.first == nil && values.median == 8 && values.p95 == 10 && values.worst == 10)
    let series = FrameDistribution([100] + (1...99).map { Double($0) })
    #expect(series.first == 100 && series.p95 == 95 && series.p99 == 99)
    #expect(series.overBudget == 92 && series.missing == 0)
    #expect(FrameDistribution([]).p99 == nil)
}
