# Codex transcripts in Lil Code for Mac

A reader should see **what Codex is doing** while it works and **the answer** when it finishes. Keep the work one click away, with a second click for the individual calls. Show viewed images as soon as their place in the transcript is visible.

The Mac client and Pixelbook share the Codex transcript renderer. The seven reference captures are numbered in attachment order. The first table records what each shows. Read 3 → 2 → 1 as three states of the same turn. The remaining sections specify Lil Code behavior. Interaction details beyond the captures are design choices for this client.

## Seven reference states

| Reference | Visible content, from top to bottom | What changed |
| --- | --- | --- |
| 3 · Complete | Prompt → **Worked for 45s ›** → answer | One quiet row separates the prompt and the answer. |
| 2 · Work open | Prompt → **Worked for 45s ⌄** → progress paragraph → **Searched the web 9 times** → answer | The two-line paragraph and one tool summary add 99 pt. The prompt and work heading stay put. |
| 1 · Searches open | Same as 2, with nine search rows under the summary | Nine rows add 297 pt. The first line of the same answer now sits 396 pt lower than in 3. |
| 4 · End of the same answer | Linked numbered section → bullets → heading → plain-text diagram → paragraphs → actions | The fence spans the column. The answer continues below it. The jump button is gone. |
| 5 · Stopped | **You stopped after 23h 9m 43s** → progress → file and command summaries → open 48-image strip → further alternating prose and summaries | The last progress remains readable. Image links also appear inside prose. Only copy and more are visible at the end. |
| 6 · Running | Progress with inline code → compact tool summaries → open 15-image strip → more activity → context compaction | A separate **Working 17m 18s** indicator sits above the composer. |
| 7 · Running, group open | Same image strip and progress → mixed summary → individual commands and file reads | Child icons vary by operation. The visible list continues below the viewport. The timer reads **17m 25s**. |

For a fixed-width check, the first answer ink appears at y = 1046, 1244 and 1838 px in 3, 2 and 1. The captures are 3592 × 2466 px at approximately 144 dpi. Divide distances by two for the point estimates here. The 99 pt change belongs to this particular paragraph and summary. Let content determine height.

## Turn structure and defaults

```text
User prompt                                               [trailing bubble]
Worked for 45s  ⌄                                         [turn disclosure]
I’ll check the available options.                         [progress]
⌕  Searched the web 9 times  ⌄                            [group disclosure]
│  ⌕  Searched the web for …                             [individual call]
│  ⌕  Searched the web for …
│  … seven more, in order
The best fit is …                                        [answer]
Copy  ·  More                                            [answer actions]
```

The diagram shows ownership and reading order. Render the prompt, work, answer and footer as siblings. Within work, align progress paragraphs and tool headers to the same leading edge as the answer. Indent only children of a tool group. No enclosing work card, avatar, role banner or full-height timeline.

| State | Work | Answer and controls |
| --- | --- | --- |
| Running | Show public progress and groups in order. Ordinary groups start closed. Image groups start open. | Stream any explicit final-answer content in its own block. Show one elapsed-time indicator above the composer. Keep Stop in the composer. |
| Compacting | At the event position, insert a muted document icon and **Compacting context · This can take a few minutes**. | Keep the timer and the rest of the turn intact. This row has no disclosure and adds no tool count. |
| Completed with work | On the first successful completion, fold all work under **Worked for {elapsed}**. Start closed when opening completed history. | Leave the full answer, links, code and footer visible. Remove the live indicator. Reopening work inserts rows above the same answer. |
| Completed without work | Omit the empty disclosure. | Follow the prompt with the answer. |
| Stopped by the user | Show **You stopped after {elapsed}** and keep the available progress and groups in place. | Stop the timer. Keep partial content and available actions. Never manufacture a final answer. |

**Lil Code decisions for missing states.** If a duration is missing, use **Work details**, **Working** or **You stopped** as appropriate. Use elapsed wall time from the turn, never a sum of overlapping calls. Omit leading zero units, as in `45s`, `17m 18s` and `23h 9m 43s`. For a failure or interruption, retain the last content with an explicit status. Reserve “You stopped” for confirmed user stops. Keep an outstanding approval visible and actionable. If a finished turn lacks an identifiable answer, keep its content open.

Update a compaction marker in place when its state changes. Use **Context compacted** only on confirmation, otherwise remove the transient notice when work resumes. The references establish only the in-progress wording.

### Disclosure behavior

- The work section starts closed on success. Opening it reveals progress, ordinary summaries and any open image strips. Closing it hides everything inside, including images. The answer keeps its identity and text selection.
- Toggle each summary independently. Place the chevron after the label. Point it right when closed and down when open. In the captures some closed tool chevrons are invisible at rest. Show them on hover or keyboard focus without shifting the text. Make the whole header a button.
- Remember explicit open and closed choices per window, thread, turn and group. Closing a parent preserves its children’s choices. Replayed completion, a new call, a changed count, thumbnail arrival, resizing and row reuse must preserve those choices. Apply defaults only once.
- Use the visible summary as the accessible name. Expose expanded state, support Space and Return, and return focus to a collapsing ancestor if it hides the focused child. Exclude hidden rows from focus, hit testing, selection and accessibility.

## Group calls without losing their order

Use structured, displayable items from one turn. Keep the supplied sequence even when results arrive out of order. Update a call by its stable ID when a result, status or title arrives. Count it once. Never infer operations from the English text of progress or by splitting a shell command.

1. Preserve explicit provider group boundaries. Within a run, split out image views. Place any progress, final answer, user message, approval, error or compaction marker at its own position.
2. When boundaries are absent, collect consecutive ordinary calls into one group, even when the kinds differ. Flush the group before prose, a marker, an image run or the end of the turn. Resume with a fresh group afterward. One ordinary call can use its own icon and title directly.
3. Consecutive image views form a separate **Viewed N images** group. Count the images, including any with unavailable previews. Keep image calls and their ordered assets associated. End the strip at the next different item.
4. Prefer a supplied public title, including a live phrase such as “Checking the build”. Otherwise summarize known operations in a consistent order, using singular and plural nouns. For example, **Read 3 files, ran 8 commands**, **Searched files, ran 30 commands** or **Searched the web 9 times**. Count distinct file identities for the file total and retain repeated reads as individual calls. When only a call count is known, use **N tool calls**. Do not invent totals for a partially loaded group.
5. On expansion show every available child in original order, each with a type icon and one concise line. Grouping counts by kind never reorders the children. Truncate long summaries at the tail. Make the full display-safe label available to keyboard users, VoiceOver and pointer help.

For example, a command, a file read, another command, two image views, a paragraph and one search produce **four siblings**. The first header reveals three calls in command–file–command order. The second shows two thumbnails by default. The paragraph and the search follow at the original margin.

The references show two disclosure levels. **Call detail is a Lil Code extension.** Where a call supplies useful public details, allow the row to reveal its full query, command, result or error inline. Start closed. Keep a filename link independently actionable. Omit dead disclosure controls on leaves. Never expose private reasoning, raw event envelopes or credentials.

### Icon and label rules

Every summary and individual tool call gets a leading icon. Match the summary’s first named operation. A child always uses its own kind. Use muted symbols aligned with the text. The following SF Symbols are suggested equivalents.

| Kind | Symbol | Label or treatment |
| --- | --- | --- |
| Web or file search | `magnifyingglass` | **Searched the web for** followed by the query, or **Searched files** |
| File read | `book` | **Read** followed by the basename. Use a subtle dotted underline when the file can open. |
| Shell | `terminal` | **Ran** followed by a single-line command or a supplied human description. Use proportional type in the row. |
| Viewed images | `photo.on.rectangle` | **Viewed 1 image** or **Viewed N images**, then a chevron |
| Image link inside prose | `photo` | Small blue icon and linked text on the same baseline |
| Edit or other tool | `pencil` or `wrench` | Short action and target, with a useful fallback for unknown kinds |
| Computer use or MCP | `display` or `puzzlepiece` | Use a generic glyph and any supplied public name. Defer app artwork and MCP logos. |
| Context compaction | `doc.text` | Separate status row, outside tool totals |

### Images are the one default-open tool

Keep the stacked-photo header and its count even when the strip is collapsed. Use the same treatment for a single viewed image. Put a single horizontal scrolling row under it, beside the same short vertical rule used by an expanded list. Align the first thumbnail with the header text. Preserve source order, aspect ratios and a common height. Clip at the column edge, with a soft fade where more items remain. The 15- and 48-image groups both occupy one row.

Load only authorized, visible thumbnails plus a small margin. Reserve their bounds before decoding, keep placeholders for missing or inaccessible items and preserve manual collapse and horizontal offset when results arrive. Vertical gestures still scroll the conversation. A linked image in prose stays inline. It does not create an image-view event. For Lil Code, activating a thumbnail opens the available preview and Escape returns focus to that thumbnail.

## Render the answer as a document

Use the same Markdown treatment for public progress and answers. Keep prose selectable, unboxed and in the normal foreground. Reserve the secondary foreground for metadata, tools and actions.

- **Headings and lists.** Support paragraphs, headings, strong and emphasized text, emoji, ordered and unordered lists, and hanging indents. Reference 3 combines a dark number, a blue linked title, a star and a bold suffix on one line. Only the linked span should activate. Bullets are closely spaced. A standalone link below the list returns to the column edge.
- **Links.** Use blue link text for web and asset destinations. Preserve inline styles, provide keyboard focus and expose the destination. Follow only supported destinations on activation. Keep unavailable references as readable text. Never fetch arbitrary Markdown resources on layout.
- **Inline code.** Use a small neutral rounded background with monospaced text, aligned to the surrounding baseline. It should read as part of the sentence.
- **Fenced blocks.** Use a full-width panel with a quiet outline, code glyph and language name in the header. Fall back to **Plain text**. Reference 4 shows two trailing glyphs, including copy. For Lil Code, use the other slot for wrap when supported. The screenshot alone does not establish its action. Preserve indentation, blank lines, box drawing and trailing spaces. Default to horizontal scrolling for wide lines. Copy only the original contents, without fences, labels or visual line wraps. Highlight recognized languages. No line numbers by default.
- **Footer.** Place one compact row under the answer. Copy operates on the answer alone. Reference 4 also shows feedback, read-aloud and more. Expose actions only when implemented. Reference 5 has a smaller action set. Keep the separate code-copy action local to its block.

Preserve existing parser support for quotes, task items, tables, strikethrough and thematic breaks. The captures do not establish their exact styling.

## Layout targets

The captures show one light appearance at one window size. These are reference dimensions for the default text size. Let font metrics, available width and accessibility settings win. Use system semantic colors in both appearances.

| Element | Reference geometry in points | Lil Code treatment |
| --- | --- | --- |
| Reading column | 736 wide in a roughly 1190-wide pane | Center it and align the composer to both edges. Cap at 736 and keep side gutters as the pane narrows. |
| User prompt | 515.5 × 202 for eight lines, about 70% of the column | Size to content, align trailing, pale neutral fill, no tail, about 16 horizontal and 10 vertical padding, 22 corner radius. Relax the width fraction on small screens. |
| Body | 22.75 between lines, about 37 between single-line blocks | Start with 14 pt system text, about 23 pt line height and 14 pt extra between paragraphs. Use about 16 pt semibold for section headings. |
| Lists | Bullet center at +12, text at +28 | Wrap to the text indent. Keep body line spacing within a list. |
| Work | Heading center about 56 below the prompt bottom, next line center about 38 below the heading | Secondary label color, normal weight. No tool icon on **Worked for**. |
| Tool summary | Icon center +8, text +24 | Reserve a 16 pt slot for a 12–14 pt glyph. Place the chevron just after the label. |
| Expanded child | 1 pt rule at +8, icon center +32, text +48, row pitch 33 | Draw the rule only alongside the revealed children. Let details grow vertically. |
| Image strip | Starts at +24, 82 high with 4 gaps, roughly 10 corner radius | Variable widths, subtle borders, no wrapping. |
| Fence | 736 × 302 for the sample diagram, roughly 20 corner radius, 20 line pitch | Content-driven height. Start with 13 pt monospaced text, a 1 pt outline and about 20 pt side padding. |
| Live indicator | About 34 high, centered with about 7 clear above composer | Subtle capsule, purple infinity glyph, **Working** and muted elapsed time. Allow width to grow. |
| Jump to latest | About 32 across, centered above the composer | Use the circular down-arrow control when reading away from the end. |

All leading offsets are relative to the reading column. Typical light samples in the source display profile are near `#0D0D0D` for body text, `#878789` for activity, `#F3F3F3` for the prompt, `#ECECEC` for the rule and `#E8E8E8` for inline code. Use them for comparison only. Increase contrast when required. Neither the capture font family nor animation durations can be determined from these stills.

### Scrolling and focus

Use one vertical transcript. Follow the end while the reader is there. If they scroll back, preserve their visible item and offset through new output, reflow, image loads and completion. An explicit disclosure click takes precedence over following the end. Hold the clicked header still where bounds permit. If automatic folding removes the anchor, use the work header or the first surviving answer block. Jump to latest resumes following.

Keep the composer and working indicator outside the document flow. Allow content to pass beneath the soft edge fades, with enough end inset for the final row and focused controls to clear the overlays. Update the timer without recomputing transcript layout or announcing every second. Honor Reduce Motion. The additional floating ellipsis in 7 and the small gutter ticks in 5–7 have no confirmed behavior and need no new controls.

## How this fits the Mac client

Run `swift run pixelbook transcript` from `macos/`. The **Jump to state** menu follows the reference sequence 3, 2, 1, 4, 5, 6, 7. Each section is a real transcript with independent controls. Jumping between sections preserves changes. Reset restores the original disclosures, wrapping and scroll positions.

| Guide state | Try it |
| --- | --- |
| Completed | Open **Worked for 45s** above the trail recommendation. |
| Work open | Open **Searched the web 9 times**. |
| Searches open | Inspect one result and close the parent. Reopen it to verify the same query remains open. |
| Rich answer | Copy the diagram, toggle wrapping and open a route document. The footer copies the whole answer. |
| Stopped | Browse 48 landscape studies. Open an image from the strip or the linked progress text. |
| Working | Inspect the separate context marker and the open 15-image strip at 17m 18s. |
| Mixed calls | Expand a command or open an underlined filename in the same run at 17m 25s. |

The [sample conversations](../Sources/LilCodeClient/Examples/CodexExamples.swift), [tool events](../Sources/LilCodeClient/Examples/WorkExamples.swift) and [vector previews](../Sources/LilCodeClient/Examples/SampleImages.swift) are local. Both running states freeze elapsed time for repeatable comparisons. **Transcript → Playback** includes a streaming example with a running clock. The app uses a mock client. Connecting a live provider will require an adapter for authorized events and assets.

- [CodexWork](../Sources/LilCodeClient/Conversation/CodexWork.swift) defines displayable operations and turn timing. [TranscriptPlan](../Sources/LilCodeClient/Transcript/TranscriptPlan.swift) projects them into stable rows and applies per-window disclosure choices.
- [Transcript](../Sources/LilCodeClient/Transcript/Transcript.swift) anchors the viewport and mounts visible rows. [TranscriptRendering](../Sources/LilCodeClient/Transcript/TranscriptRendering.swift) uses the same AppKit views in both apps. The separate [stress test](../Sources/Pixelbook/Performance/MixedTranscript.swift) uses an experimental drawing engine.
- [MarkdownReply](../Sources/LilCodeClient/Transcript/MarkdownReply.swift) uses [MarkdownBlocks](../Packages/MarkdownBlocks/) and [SourceHighlights](../Packages/SourceHighlights/). [TranscriptAssets](../Sources/LilCodeClient/Transcript/TranscriptAssets.swift) resolves supplied image and document identifiers. Other links must be HTTP or HTTPS and require activation.
- Run `swift run pixelbook --review transcript` to capture each state in `.build/pixelbook-review/`. [Guide tests](../Tests/PixelbookTests/CodexGuideTests.swift) exercise the menu and live controls. [View tests](../Tests/LilCodeClientTests/TranscriptViewTests.swift) check geometry and focus.

## Acceptance checks

| Fixture | Pass condition |
| --- | --- |
| Completed search · 3 → 2 → 1 | One answer throughout. Work opens to two lines of progress and one closed summary. Opening the summary reveals exactly nine rows with a search icon on each. At reference size the answer moves by about 99 then 297 pt. Closing in reverse restores its position. |
| Rich answer · 4 | Links have separate hit targets. Copying the diagram preserves whitespace. Long lines scroll within the fence. Prose resumes at the original margin and the footer clears the composer. |
| Stopped · 5 | No running pill or false success. All progress remains reachable. The independent 48-image strip is initially open. Its final image is reachable by keyboard and horizontal scrolling. |
| Live · 6 | The 15-image strip opens while adjacent ordinary groups stay closed. Compaction appears once in order and never counts as a call. An elapsed-time tick leaves the reading position unchanged. |
| Mixed calls · 7 | Opening the mixed summary leaves the image strip intact. File and command rows interleave, each with the correct icon. A long label truncates while the full safe text remains available. |
| Replay and late results | Deliver a duplicate completion, reordered tool results and a late thumbnail after manual collapse. Counts, order, manual choices and the single answer remain stable. Another window can choose a different expansion state. |
| Narrow and accessible | Check a narrow pane and a wide pane, both appearances, larger text, keyboard-only navigation, VoiceOver and Reduce Motion. No horizontal transcript scroll, obscured focus, clipped controls or hidden children in the accessibility tree. |
