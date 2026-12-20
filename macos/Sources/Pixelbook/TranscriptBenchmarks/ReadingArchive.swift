import AppKit
import CryptoKit
import Foundation
import IOKit.ps

enum ReadingMode: String, Codable, CaseIterable, Sendable {
    case quick, baseline, memory, verify, limits
    var cases: [ReadingCase] {
        switch self {
        case .quick: ReadingCase.quick
        case .baseline: ReadingCase.standard
        case .memory: ReadingCase.standard.filter(\.cycleMemory)
        case .verify: ReadingCase.standard.filter { !$0.streaming }
        case .limits: ReadingCase.limits
        }
    }

    func visits(_ key: ReadingCase) -> [VisitKind] {
        switch self {
        case .memory: return key.cycleMemory ? [.retention] : []
        case .verify: return key.streaming ? [] : [.verify]
        case .baseline:
            var visits: [VisitKind] = [.primary]
            if key == .mixed || key == .code { visits += [.delayed200, .delayed1000] }
            if !key.streaming && key != .tools { visits.append(.reopen) }
            return visits
        case .quick, .limits: return [.primary]
        }
    }
}

func readingDigest(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

struct ReadingBuild: Codable, Sendable {
    var version: String
    let digest: String
    let toolchain: String?
    let examples: String?

    init(executable: URL, revision: String?) throws {
        digest = readingDigest(try Data(contentsOf: executable, options: .mappedIfSafe))
        let plist = executable.deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent(
            "Info.plist")
        let info = (try? Data(contentsOf: plist)).flatMap {
            try? PropertyListSerialization.propertyList(from: $0, format: nil) as? [String: Any]
        }
        toolchain = info?["PixelbookToolchain"] as? String
        examples = info?["PixelbookExamples"] as? String
        let source = info?["PixelbookRevision"] as? String
        version =
            revision ?? source.flatMap { $0.count == 40 && $0.allSatisfy(\.isHexDigit) ? $0 : nil }
            ?? String(digest.prefix(10))
    }

    func sharesExamples(with other: Self) -> Bool {
        digest == other.digest || (examples != nil && examples == other.examples)
    }
}

struct ReadingRecord: Codable, Sendable {
    let build: Int
    let round: Int
    let hash: String
    let folder: String
    let result: ReadingResult
}

struct ReadingEnvironment: Codable, Equatable, Sendable {
    let hardware: String
    let memoryGiB: Int
    let system: String
    let hz: Int
    let scale: Double
    let width: Double
    let height: Double
    let debug: Bool
    let lowPower: Bool
    let power: String
    let reducedMotion: Bool
    let font: Double
    let locale: String

    @MainActor static func current() throws -> Self {
        guard let screen = NSScreen.screens.max(by: { $0.maximumFramesPerSecond < $1.maximumFramesPerSecond })
        else {
            throw ReadingError.message("No display")
        }
        let host = ProcessInfo.processInfo
        let snapshot = IOPSCopyPowerSourcesInfo()?.takeRetainedValue()
        let power = snapshot.flatMap { IOPSGetProvidingPowerSourceType($0)?.takeUnretainedValue() as String? }
        var buffer = [CChar](repeating: 0, count: 128)
        var length = buffer.count
        sysctlbyname("machdep.cpu.brand_string", &buffer, &length, nil, 0)
        let hardware = String(
            decoding: buffer.prefix(while: { $0 != 0 }).map { UInt8(bitPattern: $0) }, as: UTF8.self)
        return Self(
            hardware: hardware, memoryGiB: Int(host.physicalMemory >> 30),
            system: host.operatingSystemVersionString, hz: screen.maximumFramesPerSecond,
            scale: screen.backingScaleFactor, width: screen.frame.width, height: screen.frame.height,
            debug: _isDebugAssertConfiguration(), lowPower: host.isLowPowerModeEnabled, power: power ?? "Unknown",
            reducedMotion: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion,
            font: NSFont.preferredFont(forTextStyle: .body).pointSize, locale: Locale.current.identifier)
    }
}

struct ReadingArchive: Codable, Sendable {
    static let format = 1
    let version: Int
    let id: String
    let date: Date
    let mode: ReadingMode
    let environment: ReadingEnvironment
    let builds: [ReadingBuild]
    var records = [ReadingRecord]()
    var complete = false

    static var root: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Pixelbook/TranscriptBenchmarks", isDirectory: true)
    }
    static func recent(in root: URL = root) -> [Self] {
        let locations =
            (try? FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? []
        return locations.compactMap { url -> Self? in
            guard let data = try? Data(contentsOf: url.appendingPathComponent("report.json")),
                let run = try? JSONDecoder().decode(Self.self, from: data),
                run.version == format, run.id == url.lastPathComponent, !run.builds.isEmpty
            else { return nil }
            return run
        }.sorted { $0.date > $1.date }
    }

    /// Write a small index after each visit. A crash cannot erase earlier workers.
    func save(to directory: URL) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(self).write(to: directory.appendingPathComponent("report.json"), options: .atomic)
        let keys = Set(records.flatMap { $0.result.values.keys }).sorted()
        var lines = [(["build", "round", "scenario", "kind", "status", "folder"] + keys).joined(separator: ",")]
        for item in records {
            let result = item.result
            let info = [
                builds[item.build].version, String(item.round), result.scenario.rawValue, result.kind.rawValue,
                result.status, item.folder,
            ]
            let values = keys.map { key in
                result.values[key].map { value in String(format: "%.4f", value) } ?? ""
            }
            lines.append((info + values).joined(separator: ","))
        }
        try (lines.joined(separator: "\n") + "\n").write(
            to: directory.appendingPathComponent("summary.csv"), atomically: true, encoding: .utf8)
    }

    func samples(_ scenario: ReadingCase, kind: VisitKind = .primary, build: Int = 0) -> [ReadingRecord] {
        records.filter { $0.result.scenario == scenario && $0.result.kind == kind && $0.build == build }
    }

    func compatible(with other: Self, _ scenario: ReadingCase, kind: VisitKind = .primary) -> Bool {
        if scenario == .tools {
            guard let build = builds.first, let reference = other.builds.first,
                build.sharesExamples(with: reference)
            else { return false }
        }
        guard version == other.version, environment == other.environment, mode == other.mode,
            builds.first?.toolchain == other.builds.first?.toolchain,
            let hash = samples(scenario, kind: kind).first?.hash
        else { return false }
        return other.samples(scenario, kind: kind).first?.hash == hash
    }
}

extension ReadingResult {
    var status: String {
        if !failures.isEmpty { return "Failed" }
        if !invalid.isEmpty { return "Invalid" }
        if !warnings.isEmpty { return "Review" }
        return "Measured"
    }
}
