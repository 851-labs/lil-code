# MarkdownBlocks

Parse the complete reply with `MarkdownParser.parse(source)` after each update.
For long replies, run the parser on a worker task. The result owns its text,
blocks and inline spans. All ranges are UTF-16 offsets in the returned display
text. Later input can change earlier blocks, including Setext headings, tables
and reference links.

Use `document.sharedPrefix(with: previous)` to count unchanged leading blocks
and inline spans after parsing. It compares exact display text and formatting,
including link destinations. A renderer must also check its own inputs, such
as image availability. The Mac client reuses a selectable run of prose only
when a code panel still separates it from the rest of the reply.

The parser keeps HTML literal and images as alt text. Link destinations are
untrusted strings. It decodes numeric and common named character references and
keeps other names literal. A failed parse or an input exceeding the 16 MiB
input, 262,144 node or 16 MiB expanded link limits returns the original text
as a plain paragraph.

## Attribution

[MD4C](https://github.com/mity/md4c/tree/f9e5eb232b95b737373ae706648cb75bd259ed1a)
by Martin Mitáš is distributed under the [MIT license](Sources/CMD4C/LICENSE.md).
The upstream files `src/md4c.c` and `src/md4c.h` are in `Sources/CMD4C/` and
`Sources/CMD4C/include/` respectively. The only local changes explicitly cast two
bounded line offsets to MD4C’s 32-bit offset type for Clang and trim a trailing
space in a header comment. The package builds without fetching dependencies.
