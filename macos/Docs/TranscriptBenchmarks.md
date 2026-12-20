# Transcript benchmarks

In Pixelbook open **Transcript → Benchmarks**, choose **Quick** and click **Run**.
Select a row to inspect a pause, change the history metric, or **Replay row**.
**More details** shows the jump, resize, return and window control measurements.
**Show files** opens the summary, raw timings, fixtures and any saved images.
**Pin** marks a run as the local reference for that mode. Pixelbook shows a
pinned Baseline when you next open the page.

Use an unlocked Mac on power. Keep the display mode, scaling and other workloads
constant. Leave the test window visible. It ignores clicks and directs all
synthetic input to its own controls. Stop from Pixelbook or leave the page
to cancel a run. Results stay local.

## What runs

| Mode | Work |
| --- | --- |
| Quick | First scroll and one full scrub of normal chat, long history, mixed reply and long code. Also type during a 30-second stream. |
| Baseline | Test the complete set below, including separate first selections, warm returns and delayed first input. |
| Memory | Sample process footprint during ten open, traverse and close cycles for history, mixed reply and code. |
| Visual checks | Replay named positions at two widths. Check text ranges, links, selection, copy and controls. Save images of the example viewport. |
| Limits | Try 100,000 messages, a 1 MiB paragraph, 640 fences, 4,000 multilingual lines, a 64 KiB line and a ten-minute stream. |

Each worker opens the actual client window with the sidebar, composer, AppKit
transcript, Markdown and syntax highlighting. Local data feeds the conversation
model. No login, network, provider or private history is involved. The separate
`transcript-stress` example and `--benchmark` measure the drawing package.

The baseline has seven families.

- A three-turn exchange and a session with 360 messages.
- 10,000 messages with code in every fifth reply.
- One 74 KiB reply containing 467 prose and code sections, plus an equal-size prose control.
- One Swift fence with 10,000 numbered lines.
- Rich Markdown with 132 sections and a smaller block sampler covering tables,
  lists, references, multilingual text, diagrams and code.
- Seven work states with disclosures, nine searches and strips of 15 and 48
  thumbnails. Delayed and unavailable images, a diff, an approval and an error
  exercise additional controls.
- Streaming with 20 packets of 64 bytes and eight local composer edits per
  second. Read away from the end between seconds 10 and 20, then jump back.
  Include a split emoji, an unfinished fence, a late reference and a separate
  cancellation at second 25 that uses the first 500 packets of the identical
  stream, before its late reference definition.

In Visual checks, the numbered responses must agree with their message IDs.
Check the middle prompt and section 234 of the large mixed reply. The image
tests preserve focus and the selection in the composer as thumbnails arrive.
The replay inspects the accessibility order exposed by AppKit. Check any
warning with VoiceOver, which can apply its own navigation order.

## Reading a result

| Column | Meaning |
| --- | --- |
| Open | Milliseconds from starting the worker to a readable viewport. Includes process launch, decoding, layout and the window probe. OS caches can be warm. |
| First | Worst gap in the first six 60-point wheel steps, including the delay before movement. For mixed text and code repeat at 200 ms and 1 s after open. |
| Scrub | Estimated moving frames per second on an elapsed-time path across the full scroll range. Three return trips, three seconds per direction. |
| Blanks | Empty viewport samples during scrub. The trace includes the denominator and wrong-content checks. Images are checked separately. |
| Resize | p95 milliseconds from scheduled width change to the window signal during two 1,180 → 800 → 1,180 point sweeps. Inspect resize work and skipped sizes alongside it. |
| Misses | Estimated skipped refreshes from the observed intervals during scrub. Each gap is rounded to refresh periods, with one period free. |
| MiB | Client physical footprint after two seconds idle. The trace also records 100 ms samples, peak, empty and retained measurements where applicable. |

Wheel tests run at 600 and 7,200 pt/s. Repeat the slower gesture starting 60 pt
above the end to distinguish following the tail from reading. Check travel
against the request. The case details also show jump, select, return, typing and
streaming times. Jump uses a known destination. Text search is outside this suite.

**Presentation is estimated.** A tiny Metal marker in the window joins the
AppKit transaction. Count only a changed viewport with a draw witness and
a distinct nonzero presentation time. No transcript pixels are drawn by the
marker. After scrolling or typing, a one-second control holds the viewport
still. Its cadence and time from sampling to presentation show how quickly
the signal can respond. Typing also includes the wait until input is sent.
Keep these measures separate. Subtracting two p95s cannot isolate editor time.
The overall rate includes startup delay. The trace separates steady cadence, input latency,
work, gaps and missing receipts. An image replay samples particular checkpoints
and cannot certify every displayed pixel.

At 120 Hz aim for at least 119 moving frames/s, p99 gaps under 10 ms and
p95 typing and live update latency under 33 ms. Inspect motion gaps over
25 ms. Keep correctness failures visible even when a time improves. A
timeout, wrong line, lost edit or unexpected movement fails the check.
An obscured window or thermal pressure invalidates timing. p95 requires
100 samples and p99 requires 1,000. Quick can expose problems but cannot
establish sustained 120 Hz.

## Reproduce or compare

Run these from `macos/`. Building requires the SDK and tools in the Mac README.

```sh
Scripts/build-app pixelbook
bin=.build/Pixelbook.app/Contents/MacOS/pixelbook
"$bin" --transcript quick
"$bin" --transcript baseline --repeat 3
"$bin" --transcript baseline --case code
"$bin" --transcript verify
"$bin" --transcript memory
```

Default storage is `~/Library/Application Support/Pixelbook/TranscriptBenchmarks`.
Use `--output DIRECTORY` to save elsewhere. A clean bundled build records its
Git revision and toolchain. All builds record the binary hash. `--revision SHA`
can label a known build. Each run writes `report.json` and `summary.csv`.
The bundled build also fingerprints the compiled work and image examples.
Different example sources prevent a comparison of the Tools and images case.
Each visit has its own directory and `trace.json`. Trace times are seconds on
one monotonic clock. Summary latencies are milliseconds. The table uses the
median of each visit's result, except for the total blank samples. Select a
case to see the number of content checks, missing signals and skipped sizes.

To check a rate from the trace, start with `intervals.scrub.initial`. Keep a
frame only if its presentation follows its paint, advances the previous
presentation time and changes the position by more than 0.01 pt. Divide the
count by the seconds from `intervals.scrub.begin` to the later of
`intervals.scrub.end` and the final accepted presentation. The first gap
starts at the beginning of the interval.

**Compare…** runs five alternating pairs with another trusted local Pixelbook
app. For ten pairs use `--against /path/to/Pixelbook.app --repeat 10`.
Compare the same bundle against itself first to estimate noise. The second
largest absolute change across ten identical pairs sets the noise threshold.
A suspected regression must exceed that noise and 5% for time or memory, or
2 FPS for rate. Confirm it only if the median still exceeds the threshold and
at least eight of ten pairs are worse. Historical deltas alone never confirm it.

Preserve input bytes and event timing across revisions. When adding Markdown
behavior, add a focused example and a large repeated case, then rerun the
original suite. Change the suite version for incompatible measurement changes.
