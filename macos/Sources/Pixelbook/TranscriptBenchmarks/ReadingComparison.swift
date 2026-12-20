import Foundation

/// Pair rounds from the same run only. A historical delta is useful context,
/// but never enough evidence to call a regression.
struct ReadingComparison {
    let change: Double
    let pairs: Int
    let worse: Int
    let threshold: Double
    let calibrated: Bool
    var flagged: Bool { change > threshold }
    var confirmed: Bool { flagged && calibrated && pairs >= 10 && worse * 10 >= pairs * 8 }

    static func deltas(_ pairs: [(Double, Double)], fps: Bool) -> [Double] {
        pairs.compactMap { current, reference in
            if fps { return reference - current }
            guard reference > 0 else { return nil }
            return 100 * (current / reference - 1)
        }
    }

    init?(pairs: [(Double, Double)], noise: [(Double, Double)], fps: Bool) {
        let changes = Self.deltas(pairs, fps: fps)
        guard let median = changes.median else { return nil }
        change = median
        self.pairs = changes.count
        worse = changes.filter { $0 > 0 }.count
        let differences = Self.deltas(noise, fps: fps).map(abs).sorted(by: >)
        calibrated = differences.count >= 10
        threshold = max(fps ? 2 : 5, calibrated ? differences[1] : 0)
    }
}

extension ReadingArchive {
    func canPair(_ scenario: ReadingCase) -> Bool {
        guard builds.count == 2 else { return false }
        return scenario != .tools || builds[0].sharesExamples(with: builds[1])
    }

    func metric(_ key: String, for scenario: ReadingCase, kind: VisitKind = .primary, build: Int = 0) -> Double? {
        samples(scenario, kind: kind, build: build).compactMap { item -> Double? in
            let result = item.result
            guard result.invalid.isEmpty else { return nil }
            return result.values[key]
        }.median
    }

    func pairs(_ key: String, for scenario: ReadingCase, kind: VisitKind = .primary) -> [(Double, Double)] {
        guard canPair(scenario) else { return [] }
        let a = samples(scenario, kind: kind)
        let b = samples(scenario, kind: kind, build: 1)
        return a.compactMap { item in
            guard let other = b.first(where: { $0.round == item.round && $0.hash == item.hash }),
                item.result.failures.isEmpty && item.result.invalid.isEmpty,
                other.result.failures.isEmpty && other.result.invalid.isEmpty,
                let first = item.result.values[key], let second = other.result.values[key]
            else { return nil }
            return (first, second)
        }
    }

    func comparison(_ key: String, for scenario: ReadingCase, history: [Self]) -> ReadingComparison? {
        guard builds.count == 2, builds[0].digest != builds[1].digest else { return nil }
        let calibration = history.first { other in
            other.complete && other.builds.count == 2 && other.builds[0].digest == other.builds[1].digest
                && compatible(with: other, scenario) && other.pairs(key, for: scenario).count >= 10
        }
        return ReadingComparison(
            pairs: pairs(key, for: scenario), noise: calibration?.pairs(key, for: scenario) ?? [],
            fps: key.hasSuffix("FPS"))
    }
}
