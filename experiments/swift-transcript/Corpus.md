# Transcript corpus

[Corpus.samples](Sources/Corpus/Corpus.swift) builds 266 immutable snapshots
(2,078,120 bytes of UTF-8 source). The examples are original MIT-licensed test
data, including the [five primary snippets](Sources/Corpus/Snippets.swift) and
[edge cases](Sources/Corpus/Edges.swift). No session traces, local files, network
access or platform randomness enter the samples.

| Group | Markdown | Code | What it tests |
| --- | ---: | ---: | --- |
| tiny | 5 | 5 | One-line code and its fenced form |
| reply | 10 | 5 | A weather report in Swift, Rust, TypeScript, JavaScript and Python, plus five two-language replies |
| stream | 95 | 40 | Whole snapshots of a growing reply or source file |
| 4k, 32k, long | 15 | 15 | Seeded arrays in the five languages, each in a corresponding fence. The 128 KiB fences remain open |
| prose, dense | 5 | 0 | Plain paragraphs at 4 and 32 KiB, plus formatted reports with links, lists and tables at 4, 32 and 128 KiB |
| boundaries | 16 | 0 | Nested blocks, escapes, links, entities, Unicode, mixed line endings and unfinished input |
| stress | 6 | 15 | Delimiter runs, deep quotes, repeated references, long Unicode lines, CRLF and unfinished strings |
| aliases | 0 | 5 | The same snippets under shorthand, mixed-case or annotated tags |
| broader | 0 | 22 | Short examples from additional languages and formats |
| controls | 0 | 7 | Disabled, plain and unknown languages, expected to return no tokens |
| **Total** | **152** | **114** | |

Each primary language has 19 Markdown and 8 code snapshots in increasing
order. The Markdown cuts include a split emoji sequence, a Setext underline,
a table separator, incomplete fences and a late reference definition. Code
cuts use Unicode scalar offsets and include the complete snippet. A stream
measurement thus exercises repeated whole-source calls, without incremental
state. The large arrays and reports are synthetic scaling tests. The broader
examples are smoke tests. Report controls separately from useful highlighting.

The generator restarts SplitMix64 at seed `0x851_C0DE` for each size and
language. It appends complete rows or sections through the requested byte
threshold before adding closing syntax. Sizes can exceed their targets slightly.
To check input identity, iterate samples in declaration order. For each, hash
the ID, group, language (empty for Markdown) and source in that order. Prefix
each UTF-8 field with its decimal byte count and an ASCII colon. The SHA-256
of this concatenation is
`dc4d1a699b2c6ec2e97126f84408d7f6ee31331f44a7b7eaeff7a64bb15e4cb4`.
