extension Corpus {
    static let boundaries: [(String, String)] = [
        ("setext", "Pending changes\nsecond *line*\n------\n\n---\n\n### Done ###"),
        ("depth", "> 7) Review\n>    - [x] run\n>      1. open\n>    - [ ] close\n> 8) report"),
        ("loose", "- first\n\n  second paragraph\n\n  > quote\n  >\n  > > nested\n\n- next\n-"),
        ("breaks", "One  \r\nTwo\\\r\nThree\nFour\rFive\tend"),
        ("indented", "    let x = 1\n\n\tlet y = 2\n\n  ~~~js name=☀️\n   return 1;\n  ~~~"),
        ("code", "`` a ` b `` and ``` `**c**` ``` and `first\nsecond` with \\` and \\*stars\\*"),
        ("autolink", "Visit https://example.org/a(b). Or <hi@example.org>, www.example.org and name@example.org."),
        ("entities", "A\u{0}B &#x1F321; &amp; &COPY; &nbsp; &unknown; &#0; &#xD800; <b>literal</b>"),
        ("image", "![alt *text*](chart.svg) [**more** ![🔎](icon.svg)](/help?q=1&amp;l=en \"Help\")"),
        ("refs", "[a][My  Key] [my key][] [MY KEY] [absent]\n\n[my key]: <bar baz> 'details'\n[my key]: /later"),
        ("table", "| A | B | C | D |\n| --- | :--- | :---: | ---: |\n| 💡 | `x\\|y` | a\\|b | **z** |\n| x | |"),
        ("unicode", "🇨🇱 e\u{301} é **👩🏽‍🔧 *한글*** ~~سطر~~\n\n> [🪶](#鳥) \u{200d}🧭"),
        ("incomplete", "Before [target](path_(a)\n\n> **unfinished `` text\n\n- [ ] partial\n  ```rs\n  let y = \""),
        ("nested-fence", "1. Open\n\n   ````markdown\n   ```py\n   x = 1\n   ```\n   ````\n\n2. Close"),
        ("lazy-quote", "> First line\nsecond line\n> last line\n\n> 1. note\n>    continued\n> 2. stop"),
        ("unfinished-emphasis", "a_b_c ***mix** with ~~deleted *word*~~ and **unmatched _tail"),
    ]

    static let stress: [(String, String)] = [
        ("open-links", String(repeating: "[link ", count: 1024) + "📍"),
        ("unmatched", String(repeating: "*_x~ ", count: 1536)),
        ("ticks", (1...96).map { String(repeating: "`", count: $0) + " x " }.joined()),
        ("quotes", String(repeating: "> ", count: 64) + "deep **leaf**"),
        ("references", String(repeating: "[station][s] ", count: 512) + "\n\n[s]: /data?q=1&amp;n=2"),
        ("unicode-line", String(repeating: "測定値 👩🏽‍🔧 e\u{301} 🇯🇵 ", count: 1024)),
    ]

    static let broader: [(String, String)] = [
        ("json", #"{"city":"Zürich","degrees":-4.5,"missing":false,"rows":[null,1e2]}"#),
        ("json5", "{/* note */ active: true, hex: 0xFA, name: '🌤',}"),
        ("yaml", "---\nstations:\n  - id: &primary '東京'\n    value: 22.3\nselected: *primary"),
        ("toml", "[station.main]\nname = \"Lima\"\nenabled = true\nsamples = [1, 3, 5]"),
        ("sh", "#!/bin/sh\nfor city in \"$@\"; do\n  printf '%s\\n' \"${city:-Oslo}\" # fallback\ndone"),
        ("diff", "@@ -1,2 +1,2 @@\n const city = 'Lima';\n-let n = 0;\n+let n = 1;"),
        ("sql", "SELECT city, MAX(value) AS peak FROM readings WHERE unit = '°C' GROUP BY city;"),
        ("go", "package report\nimport \"fmt\"\nfunc main() { fmt.Printf(\"%s %.2f\", \"東京\", 25.4) }"),
        ("java", "record Reading(String city, double value) { boolean valid() { return Double.isFinite(value); } }"),
        ("kotlin", #"data class Reading(val city: String, val value: Double) { fun format() = "$city: $value" }"#),
        ("ruby", "def summary(rows)\n  rows.map { |r| \"#{r.city}: #{r.value}\" }.join(\"\\n\")\nend"),
        ("c", "#include <stdint.h>\nuint32_t mask(unsigned i) { return 1u << (i & 31u); }"),
        ("cpp", "template<class T> constexpr T peak(T a, T b) noexcept { return a < b ? b : a; }"),
        ("csharp", "public record Reading(string City, double Value) { public string Label => $\"{City}: {Value:F1}\"; }"),
        ("objective-c", "@interface Reading : NSObject\n@property (nonatomic, copy) NSString *station;\n@end"),
        ("tsx", #"const Row = ({city}: Props) => <li className="row">{city ?? "–"}</li>;"#),
        ("jsx", #"export function Row({name}) { return <span aria-label="📍">{name}</span>; }"#),
        ("html", #"<main id="report"><h1>🌤</h1><script>let x = 1;</script></main>"#),
        ("css", #".row:hover { color: var(--accent, #089); margin: 0.5rem 4px; }"#),
        ("xml", #"<station name="A &amp; B"><value unit="°C">22.3</value></station>"#),
        ("markdown", "### Results\n\n- **Peak** `27`\n\n```py\nprint('🌤')\n```"),
        ("graphql", "query Station($id: ID!) { station(id: $id) { city readings { value } } }"),
    ]
}
