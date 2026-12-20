import AppKit
import QuartzCore

struct ReadingOptions: Sendable {
    var mode: ReadingMode = .quick
    var scenario: ReadingCase?
    var rounds = 1
    var root = ReadingArchive.root
    var revision: String?
    var against: URL?
    var cases: [ReadingCase] { scenario.map { [$0] } ?? mode.cases }

    static let usage = """
        pixelbook --transcript quick|baseline|memory|verify|limits [--case ID] [--repeat 1...20]
                   [--output DIRECTORY] [--revision SHA] [--against /path/to/Pixelbook.app]
        Cases: \(ReadingCase.allCases.map(\.rawValue).joined(separator:", "))
        Use an unlocked Mac and leave the measurement window visible. Use only a trusted
        local Pixelbook build with --against. With two builds, each repeat is a matched pair.
        """

    static func parse(_ arguments: [String]) throws -> Self {
        let error = ReadingError.message(usage)
        var items = arguments.makeIterator()
        guard items.next() == "--transcript", let first = items.next(), let mode = ReadingMode(rawValue: first)
        else { throw error }
        var options = Self(mode: mode)
        while let option = items.next() {
            guard let value = items.next(), !value.hasPrefix("-"), !value.isEmpty else { throw error }
            switch option {
            case "--case":
                guard let key = ReadingCase(rawValue: value), !mode.visits(key).isEmpty else { throw error }
                options.scenario = key
            case "--repeat":
                guard let count = Int(value), (1...20).contains(count) else { throw error }
                options.rounds = count
            case "--output": options.root = URL(fileURLWithPath: value, isDirectory: true)
            case "--revision":
                guard (7...40).contains(value.count), value.allSatisfy(\.isHexDigit) else { throw error }
                options.revision = value
            case "--against": options.against = URL(fileURLWithPath: value, isDirectory: true)
            default: throw error
            }
        }
        return options
    }
}

@MainActor enum ReadingSuite {
    static func run(_ options: ReadingOptions, progress: (String) -> Void) async throws -> ReadingArchive {
        let manager = FileManager.default
        guard let executable = Bundle.main.executableURL else { throw ReadingError.message("Missing executable") }
        var programs = [executable]
        if let path = options.against {
            guard path.pathExtension == "app", let bundle = Bundle(url: path), let other = bundle.executableURL,
                other.lastPathComponent == "pixelbook",
                bundle.bundleIdentifier == "com.dylanplayer.lil-code.pixelbook"
            else { throw ReadingError.message("Choose a locally built Pixelbook.app") }
            programs.append(other)
        }
        let builds = try programs.enumerated().map { i, file in
            try ReadingBuild(executable: file, revision: i == 0 ? options.revision : nil)
        }
        let id = "\(Int(Date().timeIntervalSince1970))-\(UUID().uuidString.prefix(8))"
        var archive = ReadingArchive(
            version: ReadingArchive.format, id: id, date: Date(), mode: options.mode,
            environment: try ReadingEnvironment.current(), builds: builds)
        let root = options.root.appendingPathComponent(id, isDirectory: true)
        try manager.createDirectory(at: root, withIntermediateDirectories: true)
        try archive.save(to: root)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        var prepared = [ReadingCase: (file: URL, hash: String)]()
        for key in options.cases {
            let data = try encoder.encode(ReadingInput(key))
            let file = root.appendingPathComponent(key.rawValue + ".json")
            try data.write(to: file, options: .withoutOverwriting)
            prepared[key] = (file, readingDigest(data))
        }
        let total =
            options.cases.reduce(0) { $0 + options.mode.visits($1).count } * options.rounds * programs.count
        for round in 1...options.rounds {
            for key in options.cases {
                guard let fixture = prepared[key] else { continue }
                for kind in options.mode.visits(key) {
                    let order =
                        round.isMultiple(of: 2) ? Array(programs.indices.reversed()) : Array(programs.indices)
                    for index in order {
                        try Task.checkCancellation()
                        let name = "\(round)-\(index)-\(key.rawValue)-\(kind.rawValue)"
                        let directory = root.appendingPathComponent(name, isDirectory: true)
                        try manager.createDirectory(at: directory, withIntermediateDirectories: false)
                        progress("\(archive.records.count+1) of \(total) · \(key.title) · \(kind.rawValue)")
                        let item = ReadingRequest(
                            scenario: key, kind: kind, quick: options.mode == .quick,
                            input: fixture.file, directory: directory)
                        let result = try await runProcess(programs[index], item)
                        let record = ReadingRecord(
                            build: index, round: round, hash: fixture.hash, folder: name, result: result)
                        archive.records.append(record)
                        try archive.save(to: root)
                        progress("\(key.title) · \(result.status) · \(result.description)")
                    }
                }
            }
        }
        archive.complete = true
        try archive.save(to: root)
        progress("Saved \(root.path)")
        return archive
    }

    /// Only this process's own child can be stopped, including on cancellation.
    /// A heartbeat on the worker's main run loop catches a hung UI during long runs.
    private static func runProcess(_ executable: URL, _ request: ReadingRequest) async throws -> ReadingResult {
        let process = Process()
        process.executableURL = executable
        let resultFile = request.directory.appendingPathComponent("result.json")
        let pulse = request.directory.appendingPathComponent("pulse")
        let start = CACurrentMediaTime()
        process.arguments = [
            "--transcript-visit", request.scenario.rawValue, request.kind.rawValue,
            request.quick ? "quick" : "full", request.input.path, request.directory.path, String(start),
        ]
        try process.run()
        var failure = ReadingResult(scenario: request.scenario, kind: request.kind)
        do {
            var last = start
            while process.isRunning {
                try await Task.sleep(for: .milliseconds(250))
                if let date = try? pulse.resourceValues(forKeys: [.contentModificationDateKey])
                    .contentModificationDate
                {
                    last = CACurrentMediaTime() + date.timeIntervalSinceNow
                }
                if CACurrentMediaTime() - last > 30 {
                    failure.failures.append("Timed out after 30 seconds without progress")
                    break
                }
            }
        } catch {
            if process.isRunning { process.terminate() }
            throw error
        }
        if process.isRunning {
            process.terminate()
            try await Task.sleep(for: .milliseconds(500))
            if process.isRunning { kill(process.processIdentifier, SIGKILL) }
        }
        process.waitUntilExit()
        try? FileManager.default.removeItem(at: pulse)
        if !failure.failures.isEmpty { return failure }
        guard process.terminationStatus == 0, let data = try? Data(contentsOf: resultFile),
            let outcome = try? JSONDecoder().decode(ReadingResult.self, from: data),
            outcome.scenario == request.scenario, outcome.kind == request.kind
        else {
            failure.failures.append("Worker exited \(process.terminationStatus) without a complete report")
            return failure
        }
        return outcome
    }

    private static func worker(_ arguments: [String]) async throws {
        guard arguments.count == 7, let key = ReadingCase(rawValue: arguments[1]),
            let kind = VisitKind(rawValue: arguments[2]), let start = Double(arguments[6])
        else {
            throw ReadingError.message("Invalid transcript worker arguments")
        }
        let job = ReadingRequest(
            scenario: key, kind: kind, quick: arguments[3] == "quick",
            input: URL(fileURLWithPath: arguments[4]), directory: URL(fileURLWithPath: arguments[5]))
        let visit = try ReadingVisit(request: job, launch: start)
        let pulse = job.directory.appendingPathComponent("pulse")
        let timer = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { _ in
            if getppid() == 1 { exit(2) }
            MainActor.assumeIsolated {
                if CACurrentMediaTime() - visit.clock.lastProgress < 6 {
                    try? Data().write(to: pulse, options: .atomic)
                }
            }
        }
        defer { timer.invalidate() }
        try await visit.run()
    }

    static func command(_ arguments: [String]) {
        let worker = arguments.first == "--transcript-visit"
        NSApp.setActivationPolicy(worker ? .accessory : .prohibited)
        Task { @MainActor in
            do {
                if worker {
                    try await self.worker(arguments)
                } else {
                    let archive = try await run(ReadingOptions.parse(arguments)) {
                        print($0)
                        fflush(nil)
                    }
                    if archive.records.contains(where: {
                        !$0.result.failures.isEmpty || !$0.result.invalid.isEmpty
                    }) {
                        exit(2)
                    }
                }
                exit(0)
            } catch {
                FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
                exit(1)
            }
        }
        NSApp.run()
    }
}

extension ReadingResult {
    var description: String {
        let metrics = [
            "cold", "firstGapMax", "scrubFPS", "scrubGapP99", "resizeLatencyP95", "updateP95", "typingP95",
            "select1", "warm1", "growthMiB", "snapshots", "settledMiB",
        ]
        return
            (metrics.compactMap { name in
                values[name].map { "\(name) " + String(format: "%.2f", $0) }
            } + failures + invalid).joined(separator: " · ")
    }
}
