import Foundation
import LilCodeClient

enum ReadingCase: String, CaseIterable, Codable, Sendable {
    case short, chat, history, mixed, prose, code, markdown, blocks, tools, live, cancel
    case massive, paragraph, fences, unicode, longLine, soak

    var title: String {
        switch self {
        case .short: "Three turns"
        case .chat: "360 messages"
        case .history: "10,000 messages"
        case .mixed: "74 KiB mixed reply"
        case .prose: "74 KiB of prose"
        case .code: "10,000 Swift lines"
        case .markdown: "Rich Markdown"
        case .blocks: "Block sampler"
        case .tools: "Tools and images"
        case .live: "Live reply"
        case .cancel: "Stop mid-reply"
        case .massive: "100,000 messages"
        case .paragraph: "1 MiB paragraph"
        case .fences: "640 code blocks"
        case .unicode: "4,000 Unicode lines"
        case .longLine: "64 KiB line"
        case .soak: "10 minute stream"
        }
    }

    static let quick: [Self] = [.chat, .history, .mixed, .code, .live]
    static let limits: [Self] = [.massive, .paragraph, .fences, .unicode, .longLine, .soak]
    static let standard = allCases.filter { !limits.contains($0) }
    var streaming: Bool { self == .live || self == .cancel || self == .soak }
    var motion: Bool { !streaming && ![.short, .tools, .longLine].contains(self) }
    var cycleMemory: Bool { [.history, .mixed, .code].contains(self) }
    var streamSeconds: Int { self == .soak ? 600 : self == .cancel ? 25 : 30 }
}

/// Create fixtures before the worker starts. The worker pays for reading, decoding
/// and building the conversation, including all messages outside the viewport.
struct ReadingInput: Codable, Sendable {
    let scenario: ReadingCase
    let turns: [PlaybackTurn]
    let stream: Data
    static let ticks = "```"

    init(_ scenario: ReadingCase) {
        self.scenario = scenario
        if scenario == .cancel {
            // Stop at the same packet the live visit sees. A shorter generated
            // answer would add its closing reference and completion message.
            stream = Self.feed(count: ReadingCase.live.streamSeconds * 20).prefix(scenario.streamSeconds * 64 * 20)
        } else {
            stream = scenario.streaming ? Self.feed(count: scenario.streamSeconds * 20) : Data()
        }
        switch scenario {
        case .chat, .short, .history, .massive, .live, .cancel, .soak:
            let count =
                switch scenario {
                case .short: 3
                case .history: 5000
                case .massive: 50000
                default: 180
                }
            turns = (0..<count).map { Self.chat($0, terse: count >= 5000) }
        case .tools: turns = []
        default: turns = [PlaybackTurn("Review the examples.", Self.body(scenario))]
        }
    }

    private static func body(_ scenario: ReadingCase) -> String {
        func swift(_ code: String) -> String { "\(ticks)swift\n\(code)\n\(ticks)\n" }
        let para =
            "I fixed the bug that reset the scroll position after opening a saved reply. The original input and the tests still agree.\n\n"
        switch scenario {
        case .mixed:
            var feed = LocalStream(id: 0)
            for _ in 0..<1184 { feed.receive() }
            return String(decoding: feed.bytes, as: UTF8.self).replacingOccurrences(of: "~~~", with: ticks)
        case .prose: return String(String(repeating: para, count: 650).prefix(75776))
        case .code: return swift((1...10000).map { "let value\($0) = \($0) + 1" }.joined(separator: "\n"))
        case .markdown: return varied()
        case .blocks: return sampler
        case .paragraph:
            let text = para.replacingOccurrences(of: "\n", with: " ")
            return String(String(repeating: text, count: 1_048_576 / text.utf8.count + 1).prefix(1_048_576))
        case .fences:
            return String(
                repeating: "**Result** for item `42`. I checked the latest version.\n\n"
                    + swift("let values = [1, 2, 3]\nlet count = values.count") + "\n", count: 640)
        case .unicode:
            let words = ["café e\u{301}", "دراسة", "🧑🏽‍💻", "テキスト", "a\tb", "abc"]
            let code = (1...4000).map { i in
                "let v\(i) = \"" + String(repeating: words[i % words.count] + " ", count: 1 + (i * 7) % 38) + "\""
            }.joined(separator: "\n")
            return swift(code)
        case .longLine: return swift("// " + String(repeating: "x", count: 65533))
        default: preconditionFailure("Expected a single-reply scenario")
        }
    }

    /// Each 64-byte transport packet ends with a visible sequence number. Split a
    /// multibyte scalar over the first boundary. Decode only complete scalars.
    private static func feed(count: Int) -> Data {
        var data = Data()
        for i in 1...count {
            let line: String
            switch i {
            case 1: line = "See [the notes][note] for the latest **results**."
            case count - 2: line = "\n\n[note]: https://example.org/notes\n\nReady."
            case count - 1: line = "### Review complete"
            case count: line = "All tests passed."
            default:
                switch i % 40 {
                case 4: line = "\n\n```swift\nlet result\(i) = \(i) //"
                case 5...13: line = "let name\(i) = \"café 東京\" //"
                case 14: line = "```\n\nThe run finished."
                case 17: line = "\n> Check this result with **care**."
                case 23: line = "\n- [x] Verify `tab` and emoji 🧑🏽‍💻"
                default: line = "The sidebar still remembers this revision."
                }
            }
            var prefix = line
            if i == 2 { prefix = " " + prefix }
            let suffix = " v" + String(format: "%05d", i) + (i == 1 ? " " : "\n")
            let length = i == 1 ? 63 : (i == 2 ? 61 : 64)
            let padding = String(repeating: " ", count: length - prefix.utf8.count - suffix.utf8.count)
            data.append(contentsOf: (prefix + padding + suffix).utf8)
            if i == 1 { data.append(contentsOf: "🚀".utf8) }
        }
        return data
    }

    func chunk(_ i: Int) -> String {
        let start = i == 1 ? 63 : i * 64
        let end = i == 0 ? 63 : (i + 1) * 64
        return String(decoding: stream[start..<end], as: UTF8.self)
    }

    static let sampler = """
        # Release notes

        **Bold**, *italic*, ~~removed~~, escaped \\` and ``a ` b``. See [the guide][guide].

        > A quotation
        > 1. Nested list
        >    - [x] Check links
        >    - [ ] Check text

        | Item | Description | Count |
        | :--- | :---: | ---: |
        | café | e\u{301} · العربية · 東京 · 🧑🏽‍💻 | 1 |
        | `pipe\\|text` | Tabs and a [link](https://example.org/) | 2 |

        ---

        ```text
        input ──→ parse ──→ display
        ```

        ```swift
        let result = "A very long line for horizontal scrolling. A very long line for horizontal scrolling. A very long line for horizontal scrolling."
        ```

        ```typescript
        const check: boolean = true
        ```

        ```js
        const valid = rows.map(x => x.id)
        ```

        ```rust
        fn main() { println!("ready"); }
        ```

        ```python
        def review():
        \treturn True
        ```

        ~~~unknown
        Keep ``` inside the fence.
        ~~~

        [guide]: https://example.org/guide
        """

    static func chat(_ i: Int, terse: Bool) -> PlaybackTurn {
        let code = "\n\n\(ticks)swift\nlet value = \(i)\n\(ticks)\n\nReady."
        if terse {
            let body = i.isMultiple(of: 5) ? "Summary for file \(i)" + code : "**File \(i)** is ready."
            return PlaybackTurn("Review file \(i).", body)
        }
        let subjects = ["the search field", "the scroll position", "the saved filters", "the diff viewer"]
        let subject = subjects[i % subjects.count]
        let details = [
            "A cancelled operation now releases its observer. The tests cover a second request arriving during cleanup.",
            "I reproduced the problem with two documents open. Each document now keeps its own position.",
            "The first attempt restored a stale value after launch. I moved the check ahead of the update.",
            "The sample includes café and 東京. The selection still falls on the last visible line.",
        ]
        var s = "**Change \(i)** fixes \(subject). \(details[(i/3)%4])"
        if i.isMultiple(of: 3) {
            s +=
                "\n\n\(ticks)swift\nfunc restore\(i)(_ values: [Int]) -> Int {\n    return values.last ?? \(i)\n}\n\(ticks)\n\nAll four checks passed."
        } else if i.isMultiple(of: 2) {
            s += "\n\nI ran the \u{60}restore\u{60} tests twice. Both runs passed."
        }
        return PlaybackTurn("Can you check \(subject) in revision \(i)?", s)
    }
    static func varied() -> String {
        let text = [
            "🇸🇪 Über café e\u{301} ☕️ 🐈", "العربية توقيت", "東京、한글", "mixed text **bold** _italic_ ~~removed~~",
            "a\tb", "👩🏽‍💻 🎛️ \u{1F3F3}\u{FE0F}\u{200D}🌈",
        ]
        let ticks = Self.ticks
        return (1...132).map { i in
            let a = text[i % text.count]
            let b = String(repeating: a + " ", count: (i * 7) % 21)
            return """
                ### Review \(i) of 132

                See [item \(i)](https://example.org/\(i)) and \u{60}let id = \(i)\u{60}. \(b)

                > \(a)
                > 1. \(a) and \(i)
                > 2. check the result

                - [ ] one
                - [x] two

                \(ticks)swift
                let name\(i) = "\(b)"
                \tlet other\(i) = \(i)

                \(ticks)

                """
        }.joined(separator: "\n")
    }

}
