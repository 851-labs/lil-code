import Darwin
import Foundation

#if Export
  import Corpus

  // Keep generation and its peak memory out of the engine processes.
  struct Fixture: Encodable {
    let id: String
    let group: String
    let source: String
    let language: String?
  }

  let fixtures = Corpus.samples.map {
    Fixture(id: $0.id, group: $0.group, source: $0.source, language: $0.language)
  }
  FileHandle.standardOutput.write(try JSONEncoder().encode(fixtures))
#else
  #if MarkdownBlocks
    import MarkdownBlocks
  #elseif SwiftMarkdown
    import SwiftMarkdown
  #elseif RuneHighlights
    import RuneHighlights
  #elseif SwiftRune
    import SwiftRune
  #endif

  struct Input: Decodable {
    let source: String
    let language: String?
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

  // At the snapshot, retain one complete set of replies or named captures.
  // Returning only scalars releases that set before the next measurement.
  @inline(never)
  func pass<Output>(_ inputs: [Input], _ run: (Input) throws -> Output, _ count: (Output) -> Int)
    throws -> (Int, Snapshot)
  {
    let outputs = try inputs.map(run)
    let units = outputs.reduce(0) { $0 + count($1) }
    return withExtendedLifetime(outputs) { (units, Snapshot()) }
  }

  func measure<Output>(
    _ inputs: [Input], _ before: Snapshot, _ run: @escaping (Input) throws -> Output,
    _ count: (Output) -> Int
  ) throws {
    let ready = Snapshot()
    let (first, _) = try pass(inputs, run, count)
    let warm = Snapshot()
    let (second, held) = try pass(inputs, run, count)
    precondition(first == second)
    let released = Snapshot()
    withExtendedLifetime(inputs) {}
    withExtendedLifetime(run) {}
    let values = [before, ready, warm, held, released].map(\.fields)
    print("\(second)," + values.joined(separator: ","))
  }

  func probe() throws {
    let inputs = try JSONDecoder().decode(
      [Input].self, from: FileHandle.standardInput.readDataToEndOfFile())
    let before = Snapshot()
    #if MarkdownBlocks || SwiftMarkdown
      try measure(
        inputs, before, { MarkdownParser.parse($0.source) }, { $0.blocks.count + $0.inlines.count })
    #elseif RuneHighlights || SwiftRune
      #if RuneHighlights
        let lexer = try RuneHighlighter(libraryURL: URL(fileURLWithPath: CommandLine.arguments[1]))
      #else
        let lexer = SwiftHighlighter()
      #endif
      try measure(
        inputs, before, { try lexer.highlight($0.source, language: $0.language!) }, { $0.count })
    #elseif Host
      try measure(inputs, before, { $0.source }, { $0.utf8.count })
    #else
      #error("Choose one engine or the control host")
    #endif
  }

  try probe()
#endif
