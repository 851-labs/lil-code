public struct Sample: Sendable {
    public let id: String
    public let group: String
    public let source: String
    /// Nil means a Markdown reply. A non-nil value is a fence tag for the lexer.
    public let language: String?
}

public enum Corpus {
    public static let samples: [Sample] = {
        var result = [Sample]()

        func markdown(_ id: String, _ group: String, _ source: String) {
            result.append(Sample(id: "md-" + id, group: group, source: source, language: nil))
        }

        func code(_ id: String, _ group: String, _ source: String, _ tag: String) {
            result.append(Sample(id: "code-" + id, group: group, source: source, language: tag))
        }

        for example in Snippet.primary {
            let lang = example.language
            func pair(_ group: String, body: String, before: String = "", after: String = "\n```") {
                let id = "\(lang)-\(group)"
                code(id, group, body, lang)
                markdown(id, group, before + "```\(lang)\n" + body + after)
            }

            pair("tiny", body: example.tiny)
            pair("reply", body: example.reply,
                 before: "## Peak readings\n\nThe **station** is the key. Ignore `NaN` before comparing values.\n\n",
                 after: "\n```\n\n> Check the [sample data](#samples) with *both* reading orders.")
            code("\(lang)-alias", "aliases", example.reply, example.alias)
            code("\(lang)-unfinished", "stress", example.unfinished, lang)
            code("\(lang)-crlf", "stress", example.reply.split(separator: "\n", omittingEmptySubsequences: false)
                .joined(separator: "\r\n") + "\r\n" + example.unfinished, lang)
            code("\(lang)-escapes", "stress", #"value = ""# + String(repeating: #"\\\"🌗"#, count: 1024), lang)

            // These are whole snapshots. Split Unicode at scalar boundaries, never at arbitrary bytes.
            let scalars = example.reply.unicodeScalars
            let count = scalars.count
            var parts = [
                "Readings from \(lang) for 👩", "\u{200d}🔬", "\n===", "\n\nSee [details][data].\n\n",
                "| City | °C |\n| :--", "- | ---: |\n| **東京** | 28 |\n\n``", "`\(lang)\n",
            ]
            var previous = scalars.startIndex
            for (index, offset) in [3, 17, 65, count / 4, count / 2, count - 9, count - 1, count].enumerated() {
                let end = scalars.index(scalars.startIndex, offsetBy: offset)
                let source = String(scalars[..<end])
                code("\(lang)-prefix-\(index)", "stream", source, lang)
                parts.append(String(scalars[previous..<end]))
                previous = end
            }
            parts += ["\n``", "`\n\n[data]: ", "/station/", "2026 \"Station log\""]
            var reply = ""
            for (index, part) in parts.enumerated() {
                reply += part
                markdown("\(lang)-prefix-\(index)", "stream", reply)
            }

            // Generate each length independently, with the same row stream across languages.
            for (group, target) in [("4k", 4096), ("32k", 32768), ("long", 131072)] {
                let body = dataFile(lang, target: target)
                pair(group, body: body, before: "### Sample batch\n\n", after: group == "long" ? "" : "\n```")
            }
        }

        // Mix languages within a single message, retaining the original fence metadata.
        for (i, example) in Snippet.primary.enumerated() {
            let other = Snippet.primary[(i + 1) % Snippet.primary.count]
            markdown("mixed-\(i)", "reply", """
                # Porting the summary

                Compare **\(example.language)** and **\(other.language)** on `東京` and `Zürich`.

                1. Consume the readings.
                2. Check *finite* values.
                   - [x] Exercise empty input
                   - [ ] Test equal temperatures

                ```\(example.language) title="readings"
                \(example.reply)
                ```

                | City | Source | Status |
                | :--- | :---: | ---: |
                | 東京 | `sensor_1` | ✅ |
                | Zürich | `sensor_2` | ~~offline~~ |

                ~~~\(other.language)
                \(other.reply)
                ~~~

                > Use the [same data][fixture] for both.

                [fixture]: /examples/weather?unit=c&amp;days=3
                """)
        }

        for (size, target) in [("4k", 4096), ("32k", 32768), ("128k", 131072)] {
            markdown("dense-" + size, "dense", report(target: target, styled: true))
            if size != "128k" { markdown("prose-" + size, "prose", report(target: target, styled: false)) }
        }
        for (id, source) in boundaries { markdown(id, "boundaries", source) }
        for (id, source) in stress { markdown(id, "stress", source) }
        for (tag, source) in broader { code(tag, "broader", source, tag) }
        for tag in ["plain", "txt", "asciidoc", "imba", "marko", "rst", "unknown-language"] {
            code(tag, "controls", "let station = \"🌏\" // sample", tag)
        }
        return result
    }()

    /// SplitMix64 with wrapping arithmetic. Avoid platform-dependent random collection APIs.
    private struct Generator {
        var state: UInt64 = 0x851_C0DE
        mutating func next(_ limit: UInt64) -> UInt64 {
            state &+= 0x9e3779b97f4a7c15
            var z = state
            z = (z ^ (z >> 30)) &* 0xbf58476d1ce4e5b9
            z = (z ^ (z >> 27)) &* 0x94d049bb133111eb
            return (z ^ (z >> 31)) % limit
        }
    }

    private static func report(target: Int, styled: Bool) -> String {
        var random = Generator()
        var source = ""
        source.reserveCapacity(target + 512)
        var day = 0
        while source.utf8.count < target {
            day += 1
            let total = 100 + random.next(500)
            let missing = random.next(30)
            let peak = random.next(36)
            if styled {
                source += """
                    ### Day \(day)

                    We received **\(total)** measurements. See the [daily log](/days/\(day)).

                    - [x] Skip \(missing) missing values
                    - [ ] Check the *peak* at `station_\(day)`

                    | City | Peak |
                    | :--- | ---: |
                    | 東京 | \(peak) °C |
                    | Lima | \(peak + 3) °C |

                    > Compare with [last month][archive] before publishing.

                    """ + "\n"
            } else {
                source += """
                    Day \(day) brought \(total) measurements and \(missing) gaps. Tokyo reached \(peak) degrees.
                    Lima was three degrees warmer. The sensors still need a calibration check.

                    """ + "\n"
            }
        }
        if styled { source += "[archive]: /reports/previous" }
        return source
    }

    private static func dataFile(_ lang: String, target: Int) -> String {
        var random = Generator()
        let names = ["London", "Lima", "Me\u{301}rida", "Oslo", "東京", "Zürich", "Delhi", "🌡️-1"]
        let header: String
        switch lang {
        case "swift": header = "let readings: [(String, Double)] = ["
        case "rust": header = "const READINGS: &[(&str, f64)] = &["
        case "typescript": header = "export const readings: [string, number][] = ["
        case "javascript": header = "export const readings = ["
        default: header = "readings = ["
        }
        var source = header
        source.reserveCapacity(target + 100)
        while source.utf8.count < target {
            let name = names[Int(random.next(UInt64(names.count)))]
            let value = "\(Int(random.next(70)) - 25).\(random.next(10))"
            switch lang {
            case "typescript", "javascript": source += "\n  [\"\(name)\", \(value)],"
            default: source += "\n    (\"\(name)\", \(value)),"
            }
        }
        return source + ((lang == "python" || lang == "swift") ? "\n]" : "\n];")
    }
}
