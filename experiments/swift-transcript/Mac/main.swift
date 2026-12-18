import AppKit
import CryptoKit
import LilCodeTranscript

// Each bitmap owns a private, frame-long allocation. Holding the previous
// frame during render lets the same weak text raster cache work on all paths.
final class Backing: TranscriptBitmapStorage, @unchecked Sendable {
    let pixels: UnsafeMutableRawBufferPointer
    init(_ bytes: Int) { pixels = .allocate(byteCount: bytes, alignment: 256) }
    deinit { pixels.deallocate() }
}

struct Sample {
    let name: String
    let index, utf8, rebuilt, scanned, colored, drawn, reused: Int
    let parse, render: UInt64
    let digest: String

    func write() {
        print(
            name, index, utf8, rebuilt, scanned, colored, drawn, reused, parse, render, parse + render, digest,
            separator: ",")
    }
}

@MainActor
func run(_ args: [String]) throws {
    precondition(args.count == 3)
    let check = args[1] == "check"
    let size = CGSize(width: 704, height: 476)
    let theme = TranscriptTheme(appearance: NSAppearance(named: .darkAqua)!)
    let history = MixedTranscript.history
    let continuation = MixedTranscript.continuation
    var samples = [Sample]()
    samples.reserveCapacity(1380)

    func make() -> TranscriptRenderer {
        #if RUST
            let r = TranscriptRenderer(
                history: history, reply: MixedTranscript.reply(""), continuation: continuation,
                expanded: MixedTranscript.expanded, theme: theme, renderers: ["checks": CheckSummary()],
                libraryURL: URL(fileURLWithPath: args[2]))
            precondition(r.hasHighlighter)
            return r
        #else
            return TranscriptRenderer(
                history: history, reply: MixedTranscript.reply(""), continuation: continuation,
                expanded: MixedTranscript.expanded, theme: theme, renderers: ["checks": CheckSummary()])
        #endif
    }

    func series(_ name: String, _ count: Int, _ next: (Int) -> String) throws {
        let renderer = make()
        var previous: TranscriptFrame?
        for i in 0..<count {
            try autoreleasepool {
                let source = next(i)
                let t0 = DispatchTime.now().uptimeNanoseconds
                let rebuilt = renderer.replaceMarkdownReply("live", source: source)
                let t1 = DispatchTime.now().uptimeNanoseconds
                let frame = try renderer.render(size: size, scale: 2, overscan: 108) {
                    _, h, stride in Backing(h * stride)
                }
                let end = DispatchTime.now().uptimeNanoseconds
                withExtendedLifetime(previous) {}
                previous = frame
                let m = frame.metrics
                precondition(frame.following && m.syntaxFailures == 0 && m.drawnLines > 0)
                if name == "warm" { return }
                var digest = "-"
                if check {
                    let image = frame.image
                    precondition(image.bytesPerRow == image.width * 4)
                    let pixels = image.dataProvider!.data! as Data
                    digest = SHA256.hash(data: pixels).compactMap { String(format: "%02x", $0) }.joined()
                    precondition(renderer.replyMatches(TranscriptBlock.markdown("live", source: source)))
                }
                samples.append(
                    Sample(
                        name: name, index: i, utf8: source.utf8.count, rebuilt: rebuilt,
                        scanned: m.syntaxScans, colored: m.coloredSpans, drawn: m.drawnLines,
                        reused: m.reusedTextBlocks, parse: check ? 0 : t1 - t0,
                        render: check ? 0 : end - t1, digest: digest))
            }
        }
    }

    var warm = LocalStream(id: 0)
    try series("warm", 80) { _ in
        warm.receive()
        return String(decoding: warm.bytes, as: UTF8.self)
    }
    var stream = LocalStream(id: 0)
    try series("local", 1200) { _ in
        stream.receive()
        return String(decoding: stream.bytes, as: UTF8.self)
    }
    precondition(stream.validate(count: 1200))
    let prefix = "# Result\n\n~~~swift\n" + (0..<10000).map(MixedTranscript.fenceLine).joined(separator: "\n")
    try series("warm", 4) { prefix + "\nlet index = \($0)" }
    try series("long", 40) { prefix + "\nlet index = \($0)" }
    let unicode = "# 東京 🌍\n\n~~~swift\n" + String(repeating: "let city = \"🌱 e\u{301} 東京\" // 行\n", count: 10000)
    try series("warm", 4) { unicode + "let index = \($0)" }
    try series("unicode", 40) { unicode + "let index = \($0)" }
    let fences = [
        ("swift", "let a = \"🌍\" // 世界"), ("rust", "fn signal() { println!(\"🦀\"); }"),
        ("ts", "const result: string = 'e\u{301}';"), ("js", "const chart = () => '🌇'"),
        ("python", "def message():\n    return '東京'"),
    ]
    let mixed = (0..<100).map { i in
        let (lang, code) = fences[i % fences.count]
        return "### Test \(i) 🌎\n\n~~~\(lang)\n\(code)\n~~~\n\n"
    }.joined()
    // Changing the heading forces prefix invalidation. Unchanged rows below
    // it can still keep their mounts and avoid another syntax scan.
    try series("mixed", 100) { "## Update \($0)\n\n" + mixed }
    precondition(samples.count == 1380)
    precondition(samples.contains { $0.name == "local" && $0.colored > 0 && $0.scanned > 0 })
    for name in ["long", "unicode", "mixed"] {
        let rows = samples.filter { $0.name == name }
        let scans = rows.reduce(0) { $0 + $1.scanned }
        let colored = rows.reduce(0) { $0 + $1.colored }
        FileHandle.standardError.write(Data("\(name): \(scans) mounted scans and \(colored) colored spans\n".utf8))
        precondition(rows.allSatisfy { $0.colored > 0 } && scans > 0)
    }
    print("scene,index,utf8,rebuilt,scans,colored,lines,reused,parse_ns,render_ns,total_ns,sha256")
    for sample in samples { sample.write() }
}

_ = NSApplication.shared
try run(CommandLine.arguments)
