# The 12 Markdown differences in the frozen comparison

The [frozen parser](https://github.com/851-labs/lil-code/commit/923e563a8c0137becbe4b0ed0360a8e98448a7b5)
matched 9,988 of 10,000 deliberately malformed inputs. Ten mismatches change
visible text. One changes a paragraph's indentation and one drops a link.
The tests found no invalid UTF-16 ranges. These cases did not enter the
timing corpus. Their frequency in generated punctuation says little about
their frequency in real replies.

The IDs below give the random seed and the zero-based example number in
[noise.py](../Specs/noise.py). Seed 100 was used for development. Seed 851
was held out until the original parser was evaluated. The reference is the
MarkdownBlocks display, including its handling of unfinished input. This is
not a judgment about which rendering the Markdown specification requires.

| ID | What triggers it | What changes in Swift |
| --- | --- | --- |
| 100/17 | An underscore opens emphasis just after the fragment marker in a URL. | The link takes the opening underscore and more text. Both underscores remain visible and emphasis disappears. |
| 100/1979 | A possible web address after unmatched underscores ends with an escaped backtick. | Both parsers reject the link. Swift leaves a backslash visible before the backtick. |
| 100/3193 | A list contains an open code fence. The next line starts a new fence with a language tag outside the list. | Swift starts another code block. MarkdownBlocks keeps the second fence and its tag as paragraph text. |
| 100/3416 | Two asterisks closing bold text touch a web address and a hyphen. | Swift extends the link through the asterisks and hyphen. The bold markers stay visible. |
| 851/32 | Inline code crosses the closing parenthesis of an apparent link destination. | Swift creates a link. MarkdownBlocks keeps the brackets and treats the parenthesis as code inside struck text. |
| 851/120 | An empty nested bullet ends with extra spaces before an unindented line. | Text matches. The new paragraph remains one list level too deep. |
| 851/233 | The underscore closing emphasis after a URL touches an opening parenthesis. | Text and emphasis match. Swift omits the link on the address. |
| 851/1586 | Inline code starts with a space and the closing backtick starts a new line. | Swift joins the following text directly to the code, losing the intervening space. The NUL in the generated example is unnecessary to reproduce this. |
| 851/2269 | An inline code opener is followed by a tab and a line break. There is a space before the closer. | Swift retains extra whitespace inside the code span. Later text starts at a different offset. |
| 851/2600 | A short run of backticks followed by a heading interrupts an ordered list's open fence. | Swift shows the backtick and heading marker as paragraph text. MarkdownBlocks recognizes a heading. |
| 851/3245 | A paragraph is followed by a dash, space and pipe. | Swift consumes the bullet as a table separator, changing the block structure and losing the visible pipe. |
| 851/4809 | Double underscores enclose punctuation after a URL fragment marker. | Swift includes part of the bold text in the link and leaves the underscores visible. |

A URL can have a different destination as well as different styling. Treat
all destinations as untrusted. An interrupted fence can also change which
text is sent to the highlighter. Empty list items and ambiguous table starts
can arise while a perfectly ordinary reply is still streaming.

## After the measurement

The 12 differences above remain the result for 923e563. Subsequent
development tests use both original seeds, so neither seed is a fresh
holdout for these changes. No speed claims transfer to the revised code.

A separate change restored the precedence of list markers over table
delimiters and prevented indentation alone from starting a paragraph in an
empty nested item. It resolved 851/120 and 851/3245. In the
[broader tests](../Bench/Tests/MarkdownParityTests/BlockPrecedenceTests.swift),
the count of differences went from 96 to zero over 192 list and table
cases and from 200 to zero over 480 empty item cases. The spec, prefix,
structured and transcript comparisons remained unchanged.

A second change kept whitespace at the boundaries of multiline inline
code consistent with the surrounding paragraph. It resolved 851/1586 and
851/2269. The differential suite covers 1,764 combinations of contents,
padding, opener, closer and suffix. They now agree, up from 1,482. A
[25,000-case development sweep](../Specs/multiline.py) went from 306
differences to one. The remaining example contains a tab in an indented
block fence. Run it through the same comparator as the original noise.

Swift now resolves bare URLs and email after code, explicit links and
emphasis. A destination cannot end inside a code span. This resolves
100/17, 100/1979, 100/3416, 851/32, 851/233 and 851/4809. The
[link precedence tests](../Bench/Tests/MarkdownParityTests/LinkPrecedenceTests.swift)
cover 1,200 punctuation combinations and 720 possible code crossings.
The [link development sweep](../Specs/links.py) went from 3,170
differences to zero over 25,000 cases. It mixes web and email addresses,
labels, escapes, Unicode, punctuation and embedded controls.

Finally, after a fence leaves its enclosing list or quote, block recognition
now continues from the end of the attempted closing marker. The paragraph
keeps the full line if no block starts there. This resolves 100/3193 and
851/2600. Swift also preserves untouched tabs in fences and distinguishes the
padding of a new quote from that of later lines. This resolved the last
multiline sweep difference. The
[fence and quote tests](../Bench/Tests/MarkdownParityTests/FenceTests.swift)
cover 324 interruptions, 480 indentation combinations, 180 first and later
quote lines, and 885 isolated quotes up to the configured depth. Both
original malformed suites now pass in development. All 12 reduced examples
and their controls are ordinary regression tests. The [separate follow-up](corrected/README.md)
reports the three remaining differences on a fresh seed and includes new timings.

## Reproduce and inspect

The [original counts and IDs](markdown.json) stay attached to the measured
revision. To inspect the exact source, reference and candidate for each
difference, follow the [build instructions](../README.md) at the measured
revision, then run the following command with its benchmark binary.

```sh
python3 Specs/noise.py | "$bin/CompareMarkdown" --debug
```

The [small differential tests](../Bench/Tests/MarkdownParityTests/BoundaryTests.swift)
pair each reduced example with a nearby passing example. Run them in the
benchmark package after generation with the command below. They exercise
both parsers in the test target. The Swift candidate has no reference
dependency. The current tests require matching full documents, reference
text and valid UTF-16 ranges. The [initial characterization](https://github.com/851-labs/lil-code/commit/0619b98606ca85988c0b4db666b8df72026313be)
records the known discrepancies before the fixes.

```sh
swift test --package-path Bench -c release --scratch-path "$scratch/bench-tests"
```
