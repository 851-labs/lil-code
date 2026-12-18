// Link exactly one implementation per executable, or the no-engine host.
import Darwin
import Foundation

#if RuneHighlights
import RuneHighlights
typealias Output = RuneToken
#elseif SwiftRune
import SwiftRune
struct Output {
    let range: NSRange
    let name: String
}
#elseif SourceHighlights
import SourceHighlights
typealias Output = NamedHighlight
#elseif Wasm
typealias Output = WasmToken
#elseif Host
struct Output {
    let range: NSRange
    let name: String
}
#else
#error("Choose a probe")
#endif

struct Input: Decodable {
    let source: String
    let language: String
}

struct Snapshot {
    let blocks: UInt32
    let bytes: Int
    let peak: Int

    @inline(never) init() {
        var stats = malloc_statistics_t()
        malloc_zone_statistics(nil, &stats)
        blocks = stats.blocks_in_use
        bytes = stats.size_in_use
        var usage = rusage()
        precondition(getrusage(RUSAGE_SELF, &usage) == 0)
        peak = usage.ru_maxrss
    }

    var fields: String { "\(blocks),\(bytes),\(peak)" }
}

typealias HighlightCall = (Input) throws -> [Output]

@inline(never)
func makeHighlighter(library: URL, inputs: URL) throws -> HighlightCall {
    #if RuneHighlights
    let engine = try RuneHighlighter(libraryURL: library)
    return { try engine.highlight($0.source, language: $0.language) }
    #elseif SwiftRune
    let engine = SwiftHighlighter()
    return { sample in
        try engine.highlight(sample.source, language: sample.language).map {
            Output(range: $0.range, name: $0.name)
        }
    }
    #elseif SourceHighlights
    let engine = SourceHighlighter()
    return { sample in
        var spans = [NamedHighlight]()
        try engine.appendNamed(sample.source, language: sample.language, to: &spans)
        return spans
    }
    #elseif Wasm
    let engine = try WasmHighlights(directory: inputs)
    return { try engine.highlight($0.source, language: $0.language) }
    #elseif Host
    return { sample in
        [Output(range: NSRange(location: 0, length: sample.source.utf16.count), name: sample.language)]
    }
    #endif
}

// Keep all five arrays alive when reading the heap. Release them before
// sampling the surviving highlighter. Do not count a CLI's JSON decoding.
@inline(never)
func hold(_ samples: [Input], _ run: HighlightCall) throws -> (Int, Snapshot) {
    let results = try samples.dropFirst().map(run)
    let n = results.reduce(0) { $0 + $1.count }
    return withExtendedLifetime(results) { (n, Snapshot()) }
}

@main
struct Probe {
    static func main() throws {
        let source = FileHandle.standardInput.readDataToEndOfFile()
        let samples = try JSONDecoder().decode([Input].self, from: source)
        let library = URL(fileURLWithPath: CommandLine.arguments[1])
        let inputs = URL(fileURLWithPath: CommandLine.arguments[2])
        precondition(samples.count == 6 && MemoryLayout<Output>.stride == 32)
        let before = Snapshot()
        let start = DispatchTime.now().uptimeNanoseconds
        let run = try makeHighlighter(library: library, inputs: inputs)
        let n = try run(samples[0]).count
        let elapsed = DispatchTime.now().uptimeNanoseconds - start
        let first = Snapshot()
        let (warmCount, _) = try hold(samples, run)
        let warm = Snapshot()
        let (count, held) = try hold(samples, run)
        let released = Snapshot()
        withExtendedLifetime((source, samples, run)) {}
        precondition(warmCount == count && count > 0 && n > 0)
        let fields = [before, first, warm, held, released].map(\.fields)
        print("\(elapsed),\(n),\(count)," + fields.joined(separator: ","))
    }
}
