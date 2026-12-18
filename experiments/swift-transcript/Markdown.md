# SwiftMarkdown

This experiment implements the MarkdownBlocks snapshot API in Swift. It uses the same model and adapts the snapshot tests and entity mapping from the repository’s [MarkdownBlocks](../../macos/Packages/MarkdownBlocks) at 7279ef5. The block, table, link and inline logic adapts algorithms from [MD4C](https://github.com/mity/md4c/tree/f9e5eb232b95b737373ae706648cb75bd259ed1a), inspected in that package. Its notice follows below. No C module, parser callback, or external engine is used.

Call `MarkdownParser.parse(source)` on the whole current reply, including unfinished input. The parser scans UTF-8 lines and nested containers, collects reference definitions, then resolves inline styles directly into display text and UTF-16 ranges. This lets later definitions affect earlier spans. A new revision requires another full parse. Code and HTML remain inert, images contribute alt text and destinations remain untrusted. There is no HTML renderer. Compare structured results with the pinned MarkdownBlocks configuration, which itself differs from a full HTML implementation of CommonMark or GFM.

An ASCII prose path recognizes paragraphs with letter-led lines and no inline markup, indentation, possible URLs or hard breaks. General parsing reuses per-document arrays for delimiter matching and table cells. It appends UTF-8 slices directly into an output byte buffer and counts UTF-16 units from scalar starts, then materializes the display string once. Parser state is local to one snapshot.

The candidate bounds input at 16 MiB and additionally limits line count to 1,048,576 and list plus quote depth to 64. It budgets emitted blocks, table cells and inline nodes together and caps expanded link bytes. Budget accounting differs from MD4C’s internal event counts. It returns an unstyled document on block budget exhaustion. The scanner limits one inline region to 524,288 marks, and the table detector declines more than 65,535 columns. Unindented top-level fences with LF line endings reuse a contiguous source byte slice. Other fences rebuild normalized lines. To mirror the pinned baseline, a NUL inside a code span stays intact, while block code emits U+FFFD followed by the original NUL.

This is a prototype. In particular, arbitrary mixtures of tabs, lazy continuation and block container boundaries, malformed or deeply nested delimiters, table cells containing unresolved reference syntax, Unicode classification and URL punctuation can give different output. Known differences include emphasis crossing an apparent URL tail, escaped ticks next to a URL, and an interrupted nested fence followed immediately by a new fence with an info string. Do not treat these limits as proof of resource safety for hostile input.

## MD4C notice

# The MIT License (MIT)

Copyright © 2016-2026 Martin Mitáš

Permission is hereby granted, free of charge, to any person obtaining a
copy of this software and associated documentation files (the “Software”),
to deal in the Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, sublicense,
and/or sell copies of the Software, and to permit persons to whom the
Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included
in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF ANY KIND, EXPRESS
OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
IN THE SOFTWARE.
