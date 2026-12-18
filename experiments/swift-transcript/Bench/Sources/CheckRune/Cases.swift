// Original deterministic inputs for differential testing. No repository files or live transcripts.
import CryptoKit
import Foundation

struct Catalog {
    let names: [String]
    let aliases: [(tag: String, id: Int)]
    let captures: Set<String>

    // An independent inventory from the verified Rune source archive, including
    // names that the bridge deliberately treats as plain. Never use the candidate
    // generator's output to decide which languages the checker exercises.
    init(library: URL) throws {
        let url = library.deletingLastPathComponent().appendingPathComponent("vendor/rune-highlights/src/langs.rs")
        let data = try Data(contentsOf: url)
        let sha = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        guard sha == "c1b0fed221cbe7d3be7be7ee18e358dde6b0cd02c242e2c6e5e3f88933e32bfc" else {
            throw CheckError.unexpectedCatalog
        }
        let source = String(decoding: data, as: UTF8.self)
        func table(_ name: String) -> [String] {
            let body = source.components(separatedBy: "const \(name):")[1].components(separatedBy: "];")[0]
            return body.matches(of: #/"([^"]+)"/#).map { String($0.1) }
        }
        names = table("NAMES")
        captures = Set(table("TOKENS").dropFirst())  // skip "none"
        aliases = source.matches(of: #/\("([^"]+)", (\d+)\)/#).map { (String($0.1), Int($0.2)!) }
        guard names.count == 191, aliases.count == 447, captures.count == 74 else {
            throw CheckError.unexpectedCatalog
        }
    }
}

enum Expectation { case compare, plain, tooLarge, nonempty }

struct Probe {
    let group, tag, source: String
    let expectation: Expectation

    init(_ group: String, _ tag: String, _ source: String, _ expectation: Expectation = .compare) {
        self.group = group
        self.tag = tag
        self.source = source
        self.expectation = expectation
    }
}

private let examples = [
    (
        "swift",
        ##"""
        /// Increment μ only after decoding 👩🏽‍💻
        @MainActor func next(_ value: Int?) async throws -> String {
            /* nested /* note */ */ let n = (value ?? 0) &+ 1
            return #"value=\#(n) \#u{1F60A}"#
        }
        """##
    ),
    (
        "rust",
        ##"""
        #[derive(Clone, Debug)]
        struct Key<'a>(&'a str);
        fn read<'a>(src: &'a str) -> Option<Key<'a>> {
            /* 外 /* 内 */ */ let pat = r#"β"🦀"#;
            src.strip_prefix(pat).map(|s| Key(s))
        }
        """##
    ),
    (
        "typescript",
        #"""
        /**
         * @param {string} x - a label 🧭
         * @returns {string} the label
         */
        export const label = <T extends { id?: number }>(x: T): string =>
          `id:${x.id?.toString(16) ?? "∅"}`;
        const token = /[\p{L}\d_]+/gu;
        """#
    ),
    (
        "javascript",
        #"""
        class Cache {
          #map = new Map();
          get(k) { return this.#map.get(k) ?? `⚑${k}\n`; }
        }
        const bytes = 0x1f_2an, re = /a\/b[i-j]+/ig; // end
        """#
    ),
    (
        "python",
        #"""
        @cache
        async def greet(name: str = "👋") -> str:
            '''Line one
            line two'''
            n = 0b1001_0000
            return f"{name!r} {n:02x} {r'\t'}"
        """#
    ),
]

// A byte-for-byte seeded stream. Avoid Swift's randomized collection hashing
// and platform-dependent distributions for reproducibility.
private struct Generator {
    var state: UInt64 = 0x65C8_2E11_47C1_EBB9

    mutating func next(_ count: Int) -> Int {
        state = state &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
        return Int(state >> 32) % count
    }

    mutating func fragment() -> String {
        let pieces = [
            " ", "\t", "\n", "\r\n", "\r", "\u{0}", "é", "e\u{301}", "ह", "🤖", "界", "a\u{200d}b",
            "αβ", "()", "[", "]", "{", "}", "/*", "*/", "//", "#", "@", "..", "$", "${", "*", "-",
            "?", "\\", "\"", "'", "`", "\"\"\"", "0x0F", "1e-2", "123", "_", "id", "let ", "if ", "return ",
            "function ", "async ", "<T>", ":", ";", "!", "=", "=>", "</", ">", "/[xz]/", "\\u{1f310}",
        ]
        var result = ""
        for _ in 0..<(1 + next(96)) { result += pieces[next(pieces.count)] }
        return result
    }
}

private let mixed = #"""
    # Title **bold** [label](https://example.org/)
    ***strong italic*** ~~gone~~
    <!DOCTYPE html>
    <style>div:hover { opacity: 0.5 }</style>
    <script>let num = 1;</script>
    enum Color { Red, Green, Blue }
    /** @param {string} title */
    // a comment 🎧
    function f(x) { if (x > 42) return "⛄️"; }
    <tag a="12">ok</tag>
    +new line
    -deleted
    {"id":false,"x":1}
    key: "Ada"
    var x = 1, y = 2
    SELECT * FROM logs WHERE key = 'e';
    """#

func visitProbes(_ catalog: Catalog, core: Bool, visit: (Probe) -> Void) {
    let plain = Set(["plain", "asciidoc", "imba", "marko", "rst"])
    let primary = Set(examples.map(\.0))
    for (tag, id) in catalog.aliases {
        let name = catalog.names[id]
        if core && !primary.contains(name) { continue }
        let expectation: Expectation = plain.contains(name) ? .plain : .nonempty
        visit(Probe("alias", tag, mixed, expectation))
        visit(Probe("aliasWithInfo", " \t" + tag.uppercased() + "\tfile.ext", mixed, expectation))
    }
    var generator = Generator()
    for tag in catalog.names where !plain.contains(tag) && (!core || primary.contains(tag)) {
        for _ in 0..<256 { visit(Probe("language", tag, generator.fragment())) }
    }
    if !core {
        // Code nested in markup tests the generated dispatch table.
        for (tag, source) in [
            ("markdown", "```swift\nlet value = 4\n```\n\n```rust\nlet δ = 42;\n"),
            ("markdown", "```asciidoc\ntext\n```\n\n```unknown\n123"),
            ("html", "<!DOCTYPE html><script>const x = `👀${n}`;</script><style>h1:hover{color:red}</style>"),
            ("vue", "<template><div v-if=\"ok\">{{ data }}</div></template><script setup lang=\"ts\">let n = 1"),
            ("tsx", "export const Badge = () => <Box title={name}>Hello 👋</Box>"),
            ("json", "{\"k\":[-1.4e-3,true,null,\"\\u003e\"]}"),
            ("sh", "cat <<'END'\n$val \\n\nEND\nprintf '%s' \"$@\""),
            ("diff", "@@ -1,2 +1,2 @@\n-var x = 12\n+let x = 13\n // 文"),
        ] { visit(Probe("embedded", tag, source, .nonempty)) }
    }
    // Keep primary-language probes identical in core and full builds.
    generator = Generator(state: 0x87AF_9012_4919_CB30)
    for (tag, source) in examples {
        // Cut at scalar boundaries, even within grapheme clusters and CRLF.
        var prefix = ""
        for scalar in source.replacingOccurrences(of: "\n", with: "\r\n").unicodeScalars {
            prefix.unicodeScalars.append(scalar)
            visit(Probe("prefix", tag, prefix))
        }
        visit(Probe("complete", tag, source, .nonempty))
        for _ in 0..<4096 { visit(Probe("seeded", tag, generator.fragment())) }
        for input in [
            String(repeating: "/*", count: 512) + "🙂",
            String(repeating: "\\", count: 8_192) + "\"",
            String(repeating: "a+b;", count: 8_192),
            "\u{feff}let e\u{301} = \"\u{0}\"\r\nx\u{200c}z = 42\r",
            "let 𐐀 = \"👨‍👩‍👦‍👦 🇫🇮\"\n\u{301}\u{2028}\u{2029}",
        ] { visit(Probe("stress", tag, input)) }
    }
    for tag in [
        "", "\t", "bogus", "plain", "text", "txt", "stdout", "off", "math", "auto", "unknown",
        "asciidoc", "marko", "rst", "imba", "adoc", "restructuredtext", "swift\u{0}", "ruſt",
        "swift\u{0B}x", "swift\u{a0}file", "swift " + String(repeating: "z", count: 251),
    ] { visit(Probe("guard", tag, mixed, .plain)) }
    for tag in ["swift", " SWIFT\u{c}file", "swift " + String(repeating: "z", count: 250)] {
        visit(Probe("guard", tag, mixed, .nonempty))
    }
    visit(Probe("guard", "rs", "", .plain))
    let limit = 1 << 20
    let large = "//" + String(repeating: "🙂", count: limit / 4 - 1) + "\r\n"
    visit(Probe("guard", "swift", large, .nonempty))
    visit(Probe("guard", "swift", large + "!", .tooLarge))
    visit(Probe("guard", "unknown", large + "!", .tooLarge))
    visit(Probe("guard", "", large + "!", .plain))
    visit(Probe("guard", "swift", examples[0].1, .nonempty))
}
