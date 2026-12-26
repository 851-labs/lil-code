# Server benchmarks

## Streamed replies

Run [streaming.py](streaming.py) from `server/` on macOS or Linux. Both release builds need the scripted stream prompt, `workspace.read` and `GET /v1/events?after=CURSOR`. Each build gets its own disposable profile and one warm-up turn.

```sh
python3 -IB crates/cli/tests/system/bench/streaming.py --before "$BEFORE" --after "$AFTER"
```

`stream 8000 60 15` sends 8,000 UTF-8 bytes in 134 pieces about 15 ms apart. First text runs from sending `thread.start` to the first nonempty assistant text. For each build the client appends text from complete change groups, checks each byte offset and compares the joined reply against one final read. Server CPU covers the same turn through that final read, excluding startup and warm-up. Short runs can round to a single CPU clock tick.

The `thread.read` revision (`seq`) counts all shared record writes. Subtract six from the increase since warm-up to count assistant message saves. Starting saves the thread, turn and user item. Finishing saves the thread, turn and review patch, even without a checkout. Other activity such as sync, tools or edits would distort the count.

## Conversation lists

Run [conversations.py](conversations.py) with two trusted release binaries that support the same profile format. The script creates one encrypted temporary profile through the public API. Four fake accounts each have folderless chats and conversations in seven projects. A restricted reader sees one account in one project. No provider is configured.

```sh
python3 -IB crates/cli/tests/system/bench/conversations.py \
  --before "$BEFORE" --after "$AFTER" --threads 1024 --sections 8
```

Each case measures a fresh loopback HTTP request through JSON decoding. The harness compares the returned thread IDs with the exact expected set outside the timer. It alternates build order for four trials and discards three warm-up reads per case per trial. `all` includes archived rows, `active` excludes them, `restricted` includes archived rows visible to the narrow reader, and `selected` reads one transcript. These are refresh costs. A client should select a cached row immediately and refresh asynchronously.

With `--sections`, the newer binary then assigns every active, unpinned conversation to a section and sets host grouping. Only the newer binary sees these changes. Each trial restarts the service, checks pin order and every section member, and times `thread.list` followed by `sidebar.read`. The combined time measures the pair directly. Writes and startup stay outside the timer.

### Conversation refresh results

Build [before](https://github.com/851-labs/miso/commit/7565a9ae845111cea799c1036fb3f1703192ff97) and [after](https://github.com/851-labs/miso/commit/127eb6c593a93aae1588fbc2d155daa3aea87d21) separately with `cargo build --locked --release -p lil-code` from each checkout’s `server/`. Set `BEFORE` and `AFTER` to the two executable paths. The command above ran on Apple silicon with Rust 1.100.1. Times are milliseconds over 80 requests per case per build.

| Read | Before median | After median | Before p95 | After p95 |
| --- | ---: | ---: | ---: | ---: |
| All 1,024 conversations | 12.86 | 4.97 | 13.99 | 5.21 |
| 877 active conversations | 12.85 | 4.60 | 13.79 | 4.96 |
| 32 conversations allowed by one account and project grant | 5.22 | 1.36 | 5.57 | 1.55 |
| One selected conversation | 0.52 | 0.39 | 0.60 | 0.54 |

With eight sections, 797 members, 80 visible pins and 147 archived conversations, the layout read alone took 1.96 ms at the median. The two consecutive reads together took 7.01 ms at the median and 7.61 ms at p95. The slowest pair took 17.65 ms. Another run under load took 11.48 ms at the median and 12.74 ms at p95 for the pair. These times exclude client rendering. A 120 Hz client needs cached selection even when the typical refresh fits within 8.33 ms.

For a stress check on a heavily loaded machine, change the options to `--threads 4096 --trials 2 --samples 10 --sections 8`. All visibility and ordering checks passed. The full list median fell from 135.34 to 70.50 ms. The combined refresh with sections took 126.65 ms at the median. The selected transcript’s p95 rose from 5.59 to 6.61 ms over 20 samples. Load varied across runs, so use these observations to plan for slow refreshes and rerun the comparison on the target hardware.

## Provider benchmarks

The benchmark runners use disposable profiles and the public HTTP API. First text means the first nonempty assistant reply visible in a `thread.read` after a complete change group. This includes sandboxing, the provider adapter, change delivery and the follow-up read. The service is already running. We do not measure UI drawing or the provider’s internal token timings.

### Reference run

The [original server](https://github.com/851-labs/miso/commit/9ee51cbdecc1fc6170f6f5c5e3d1303f787e719a) and [worker changes](https://github.com/851-labs/miso/commit/4ae3bd2a6edc118743a769ef9628bb208789ddef) used Rust 1.100.1 release builds. [The launcher](https://github.com/851-labs/miso/commit/64bed00fa544e74892846dc1c0d55e9caf84ce69) runs inside the test sandbox. Measurements used a Debian 13 arm64 VM with six CPUs and 8 GiB of RAM.

Six measured pairs alternated build order after an excluded warm-up pair. Each trial sent six messages to each of four chats. Serial first-text percentiles use nearest ranks over 6 first chats, 18 additional chats and 120 follow-ups per build and agent. The installed CLIs used compiled launchers and local model replay. These runs exclude live inference and external network latency.

| CLI | First chat | Additional chat | Follow-up | Follow-up p95 | Completed follow-up |
| --- | ---: | ---: | ---: | ---: | ---: |
| Codex 0.179.0 | 78.0 → 79.0 | 76.4 → 20.4 | 57.1 → 16.1 | 58.6 → 16.8 | 65.5 → 22.5 |
| Claude Code 2.1.353 | 46.2 → 46.8 | 42.8 → 43.0 | 42.9 → 7.1 | 44.7 → 8.1 | 63.9 → 7.6 |
| OpenCode 2.6.5 | 510.8 → 506.7 | 508.3 → 27.9 | 483.0 → 18.3 | 491.9 → 25.2 | 493.0 → 19.9 |

Values are before → after in milliseconds. Columns show median time to first text unless labelled p95 or completion. All six pairs improved on median follow-up time for each CLI. The Python launcher gave a larger Codex change, 69.2 → 16.2 ms, because the old server paid Python startup on every turn.

Each parallel wave started four requests together. The model waited 50 ms per request. Throughput is the median across trials of 20 follow-ups divided by the five wave durations combined. Peak is the median sampled peak during a trial. Retained memory is the median 100 ms after the last message. Process-tree RSS includes the server, sandbox and helpers, counts shared pages repeatedly and can miss short peaks.

| CLI | Turns/s | Peak MiB | Retained MiB | Worker launches per 24 turns |
| --- | ---: | ---: | ---: | ---: |
| Codex | 32.2 → 45.3 | 739 → 228 | 27 → 228 | 24 → 1 |
| Claude Code | 29.2 → 60.7 | 547 → 575 | 26 → 575 | 24 → 4 |
| OpenCode | 4.2 → 39.2 | 1,928 → 565 | 27 → 525 | 24 → 1 |

### What changed

- Fresh process startup stayed close to the original. Warm reuse reduced follow-up time. The older build released each worker right away. Keeping workers costs idle memory. In a separate 62-second probe per provider, every worker had exited before the next message. The next message resumed the expected history with one model request.
- Sharing saved memory and reduced throughput slightly compared with one warm process per chat. In separate four-chat runs with the Python launcher, dedicated and shared workers retained 794 → 237 MiB for Codex and 1,838 → 532 MiB for OpenCode. Throughput fell from 48.2 to 45.7 and 42.9 to 39.2 turns/s respectively. Each strategy ran against the original server. Codex revisions were `445da66` and `bfc1117`. OpenCode revisions were `bfc1117` and `8dac0e1`.
- Four separate OpenCode accounts at `8dac0e1` and `a9dbff7` used four separate homes. Waiting two seconds to reclaim idle memory kept throughput near 43 turns/s and reduced retained RSS from 1,740 to 883 MiB after the burst. An earlier immediate-eviction prototype managed only 6.2 turns/s.
- The original server had no Google adapters. Six pairs compared the first working version (`c397db7`) with a warm version (`bfc1117`), using two chats against a private model. Median first text over 60 follow-ups fell from 878 to 4.8 ms for Gemini CLI 0.74.0 and 126 to 16.3 ms for Antigravity 1.5.32. The cold Gemini control included 20 delays over five seconds before the model request, with a maximum near 52 seconds. Each warm version launched twice for 12 messages and reopened both chats after restart. The final build also passed tool refusal and history checks. This measures the local adapter path only.

### Recovery under load

The scripted suite used three profiles for every combination of build, host, agent and chat count, 120 profiles in total. All recovered the interrupted receipt and saved transcripts. These are times in milliseconds from independent scripted runs. The 32-chat median includes waits for the 16 active slots. The last two columns give the range of group medians across 1, 4, 8 and 32 chats. Restart covers explicit relaunch through the first verified chat.

| Host | First text with 32 simultaneous chats | Cancel to settled | Restart |
| --- | --- | --- | --- |
| macOS | Codex 62 → 28, OpenCode 55 → 28 | 0.9–1.6 → 1.0–1.6 | 97–100 → 97–100 |
| Linux | Codex 44 → 30, OpenCode 48 → 29, Claude 81 → 76 | 1.1–1.5 → 1.3–2.0 | 58–62 → 60–68 |

## Compare two builds

Start in `server/`. Use separate, trusted release binaries and the same benchmark scripts for both. Set `BASELINE` to a revision that supports workspace cursors and the change stream. This example builds it without touching the checkout.

```sh
set -eu
lab=$(mktemp -d)
bench=crates/cli/tests/system/bench
git -C .. archive "${BASELINE}:server" | tar -xf - -C "$lab"
cargo build --release --locked --manifest-path "$lab/Cargo.toml" --target-dir "$lab/old"
cargo build --release --locked --target-dir "$lab/new"
before="$lab/old/release/miso"
after="$lab/new/release/miso"
```

### Installed CLIs with local replay

Use an unprivileged Linux account, Python 3.11+, nested Bubblewrap and GCC. Set `CODEX`, `CLAUDE` and `OPENCODE` to absolute paths to trusted native binaries. [The replay runner](../installed_bench.py) creates private network namespaces with synthetic authentication and a loopback model. It checks which prior messages each model request contains. No sign-in is needed.

```sh
"$bench/peers/build.sh" "$lab/peer" "$lab/driver"
for mode in serial parallel; do
    if [ "$mode" = serial ]; then set -- --idle-seconds 62; else set -- --concurrent; fi
    python3 -IB "$bench/../installed_bench.py" --baseline "$before" --candidate "$after" \
        --codex "$CODEX" --claude "$CLAUDE" --opencode "$OPENCODE" --native-driver "$lab/driver" \
        --sessions 4 --turns 6 --pairs 6 "$@" > "$lab/$mode.json"
done
```

Omit `--native-driver` to quantify the Python launcher cost. Claude always uses a compiled launcher. Each JSON report includes the executable hashes and samples. `bridgeImportMs` measures the Codex or OpenCode launcher starting without a provider. No time is subtracted.

For memory pressure, run just `--opencode "$OPENCODE"` with `--concurrent --separate-accounts`. Each conversation gets its own account and worker home. All use the same synthetic key. The runner measures retention again after the two-second grace period.

[Gemini CLI and Antigravity](extra/installed.py) have a separate replay with a restart. [The tool refusal check](extra/denial.py) attempts an unapproved command in a disposable environment. Use the same agent paths with both scripts. Gemini requires the extracted CLI bundle and Node.js 20+.

```sh
python3 -IB "$bench/extra/installed.py" --binary "$after" --gemini "$GEMINI_JS" \
    --antigravity "$ANTIGRAVITY" --sessions 2 --turns 6
python3 -IB "$bench/extra/denial.py" --binary "$after" --gemini "$GEMINI_JS" \
    --antigravity "$ANTIGRAVITY"
```

### Offline concurrency and recovery

[The scripted runner](run.py) uses a compiled Rust peer in place of the provider CLI. It verifies cancellation, worker failure, abrupt server exit, explicit relaunch, the original receipt on retry and all transcripts. At 32 chats it retries only explicit `busy` responses and includes that wait. After opening more than four chats, a follow-up can require a new process.

```sh
"$bench/peers/build.sh" "$lab/peer"
for version in old new; do
    if [ "$version" = old ]; then binary=$before; else binary=$after; fi
    for agent in codex opencode; do
        for count in 1 4 8 32; do
            python3 -IB "$bench/run.py" --binary "$binary" \
                --agent "$agent" --executable "$lab/peer" --count "$count" \
                --rounds 3 --repeats 3 --idle 0.2 > "$lab/$agent-$count-$version.json"
        done
    done
done
```

Use the loopback-only Linux command in [run.py](run.py) for scripted Claude. The short wait here samples retained workers. The 62-second installed replay checks expiry and reopening separately.

### Live subscriptions

[subscriptions.py](subscriptions.py) is opt-in and consumes real subscription usage. It requires a trusted, signed-in Codex or Claude Code CLI. Each pair sends eight short messages across two temporary profiles. It checks separate chat histories, unchanged permissions and duplicate receipts. Use `--help` for the explicit flags. Use [live_projects.py](../live_projects.py) separately for project editing, approval, denial and interruption. Keep results from live models separate from local replay.
