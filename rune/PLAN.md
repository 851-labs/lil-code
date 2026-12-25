# Rune client plan

A native desktop client for Lil Code, drawn entirely with [Rune](https://github.com/anomalyco/rune), that covers the whole v1 API and follows the published protocol.

## Definition of done

1. Every method in `lil-code api export`, plus the event stream, is owned by one feature and reachable from its views.
2. A test drives those views against a real server and shows the app sent each method. Where a method needs an outside account, a second device or a provider, the test shows the control, the exact request and the handled rejection. A test keeps a list of methods without that, by name. It's empty now.
3. The protocol rules below have tests.
4. The accessibility audit passes on every screen.
5. No web view, no other UI toolkit and no unsafe code.

## Protocol rules

- Verify the server, its methods and the actual grant before enabling an action. Never assume owner access.
- Each new intention gets a fresh request ID. The exact command is saved privately before it's sent. A retry sends the same bytes and only follows a press.
- When an outcome isn't known, keep the draft and show it as unconfirmed. Inspect before retrying.
- A newer choice about the same thing, confirmed or not, ends the offer to retry an older one.
- A tool that may have started is never run again without a press.
- Keep unknown statuses, events and actions. Show them as unknown. Never read them as finished or allowed.
- Send access with every turn. New conversations and blank replies start at none. Changing the project resets access to none.
- Reply with `expectedHeadTurnId`. On `stale_turn`, keep the draft, reload and ask again.
- Events are hints. Subscribe, then load. A change during a load causes one more load. Drop late replies for an older selection.
- Discard cached state when a token stops working.
- An answer can come after its connection ended. Count it, show what it brought, and never offer the same work again as if it hadn't happened.
- A saved request that acts wherever its project points can't be retried after that folder changed. For one on another device the app can't tell, so it says where it would run.
- A new token is shown once, on the Connection page. Until then its request stays saved, never the token.
- Never write secrets or keystrokes to disk, logs or errors.
- Ask for a project's access again only when this app changed the project, or a person presses Continue. A command sent with the old access is never sent again.
- After the managed server stops answering, check that it's still the same one before sending it a token.
- Keep what a person typed when access ends. Drop what the server sent.
- Spell out hidden characters in anything a person reads before deciding. An approval can't be answered in its first second on screen.

## Shape

- `crates/core`: no UI. Discovery, authority, receipts, tolerant reads, the event stream and the managed service.
- `crates/app/src/app.rs`: shared state, navigation and the only paths to the server (`read`, `load`, `send`).
- `crates/app/src/shell.rs`: the window, panels, dialogs and recovery.
- `crates/app/src/features/<name>`: one owner each. Methods, state, views and tests.
- `crates/app/src/testing.rs`: drives the real window against a real server without a screen.

Reads use one narrow token. Project tools use a token for that project with only the scope they need. Turns, approvals and admin commands go through the managed service's owner channel. A rejected call is never repeated with more authority.

## Features

| Feature | Covers |
| --- | --- |
| connection | setup, the managed service, supplied tokens, client tokens, API inspector |
| sidebar | conversations, search, pins, sections, grouping, archive, projects |
| transcript | messages, plans, tools, approvals, questions, stop, retry, fork, rewind |
| composer | new conversations, replies, steering, queue, uploads, paired hosts |
| changes | diffs, Git, checkpoints, worktrees, pull requests |
| files | browse, search, preview, edit, watch |
| terminal | native shells in trusted projects |
| accounts | agents, accounts, remote sign-in, preferences |
| devices | pairing and session import |
| work | scheduled tasks and delegated agents |
| tools | MCP connections and project extensions |

## Order

1. Core, frame and test driver.
2. All features at once, each in an isolated copy and only in its own directory.
3. Merge, then run everything together against a real server.
4. A conformance test compares the features with the server's own method list.
5. Independent reviews of protocol behavior, security, accessibility and visual quality. Fix what they find and repeat until a pass finds nothing serious.

## Conventions

- Read `app.rs`, `ui.rs`, `shell.rs` and `testing.rs` first. Stay in your feature's directory.
- Ask `app.allows(METHOD, project)` before enabling a control. Say why a control is off when it isn't obvious.
- Load only what's visible. Guard each resource with a `Gate` and reset it when its subject changes.
- Every control has a stable `.key()`, a role and a clear name.
- When a pressed control goes away, say where keyboard focus goes: `App::focus` for the press itself, `follow` for a reply, `leave` for something that happened by itself. Never move it from someone who went elsewhere. Say a result aloud when nothing visible has focus.
- Coming back to the same server goes on where the person was: the page, what they typed and what had focus. Keys and results are dropped, and a tool or terminal input that was on its way is named. Focus never moves into the message box by itself, because what's typed next would be sent to an agent.
- Connecting to another server drops what was typed for this one, so ask first and say what would go. Disconnecting keeps it.
- Menus of choices use `choices::Choices`, which draws each one in full with its detail. Rune's own list leaves the detail out. `sidebar::choice` tells projects with one name apart.
- Buttons on notices use `ui::Aside`, so a click leaves the keyboard where it is. `App::after_notice` names the notice that ended and gives the keyboard back only from there, and lets go of it when that place is gone.
- Nothing in an answer is cut off. Tables with more columns than fit are written out by `transcript/tables.rs`, one small table for each row, with every cell copied as it was written so it can't mean anything new.
- Copy is short, plain and in sentence case. Say what happened and what to do next.
- Keep files focused. Split a feature into modules when one file covers several jobs.
- Test behavior through the window with `Ui`. Prefer pressing controls to changing state.

## Run and check

- `scripts/bundle.sh` builds the app with its own copy of the server. Debug builds accept `LIL_RUNE_SCRATCH=<folder>` to keep data in that folder and credentials in memory.
- `scripts/demo.py` opens the app on a real server full of sample projects and conversations, all in one folder. Run `scripts/bundle.sh` first.
- `cargo test --workspace` needs `../server` built first. `LIL_RUNE_SNAP=<folder>` also writes a picture of each screen, and `LIL_RUNE_LIGHT=1` makes them light.
- `scripts/conformance.sh` runs the tests and fails unless the app itself completed every method.

Rune is pinned to the parent of `02cee232`. That commit rewrote node storage and broke focusing a text field by its padding.

## Known limits

- No test signs in to a real provider, runs a real agent or reaches GitHub. Pull requests run against a stand-in `gh`.
- This app never signs in to a subscription on this computer. It shows the command to run in a terminal, then connects the result.
- Agents are looked for in the usual folders and turned on by hand. Antigravity's program has to be chosen.
- A row's "Collapse file" button in a diff is Rune's own and can't be reached with Tab. The list of files above it can.
- When this Mac's own server comes back with other options, the app says so and waits for a press on Reconnect.
- A connection by address reconnects by itself with the saved token. It can't tell whether another program took over a stopped server's port. When the token is refused, it stays in the keychain but isn't sent again without a press.
- The server leaves files with private names, such as `.env` or anything in a folder called `auth`, out of Git status, searches and file lists without a flag. The app can only say so in general.
- Text follows no system size on a Mac, because Rune doesn't report one there.
- When a panel opens while someone is partway through a very wide table, the page can move, because Rune doesn't say where the parts of a message are drawn.
- A task list in an answer is announced as check boxes that can't take focus, which Rune's own audit reports. They only show what the agent wrote.
- A program in the terminal can turn off the warning for pasting several lines, as in other terminals.
- Freed memory can hold a typed key until something reuses it.
- The server has no device names, token list or token expiry, can't create a file through `file.write`, and searches file contents only.
- VoiceOver, the real Keychain, native file dialogs and native input methods were never tried. Tests use Rune's accessibility tree and an in-memory store.
- Rune's Markdown parser takes seconds on thousands of unclosed brackets, so such a message is shown as plain text.
