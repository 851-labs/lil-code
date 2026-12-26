# Services

A screen asks for things in the words of the app: find this tool, sign in, connect. A **service** lists what can be asked and what can come back. A **layer** does it. The compiler knows which services a function uses, because its `needs` row names them, and refuses a call that nobody provided a layer for.

Accounts and sign-in, and server access, are built this way. The others still use the older paths below.

## The shape

The loop of a part stays as [STRUCTURE.md](STRUCTURE.md) has it: `State`, `Msg`, `on`, `draw`, `Out`. There are no controllers. In the terms of MVVM, `State` with `on` is the view model, `draw` is the view, and the service is what the view model talks to.

1. `on` calls the service. The call returns a `core.Ticket` at once, and never waits.
2. The owner of the part calls `Service.take()` when there may be news, and gives each answer to the part's `hear`.
3. `hear` drops an answer whose ticket the state no longer waits for.
4. An owner that lets a part go calls its `close`, which ends what must not run on, and keeps calling `take()`. Answers that nobody takes stay where they are.
5. `Out` is only for what the owner alone can do, such as closing the form or showing a file panel.

`draw` has no `needs`, so it can't call a service. That is checked, not agreed.

To see one whole path, read these in order: `accounts/model/service.blood` (the contract), `AccountSetup.perform` and `hear` in `accounts/model/account_setup.blood`, and `on` in `pixelbook/examples/account_setup.blood`, which provides the mock around the same form that an app will show.

## Three layers

| Layer | Where | What it does |
|---|---|---|
| Live | `layer.blood` in the feature's `live` | Turns calls into jobs for a worker of its own, and the answers into the app's events. Only live packages know the server's protocol |
| Mock | `samples` in the feature's `model` | A small believable world, for the galleries |
| Test | `samples` in the feature's `model` | Notes each call, and answers what the test says |

Each layer borrows its data from whoever provides it, inside a `Mutex`. So every example in Pixelbook has a world of its own, and Reset starts it again. A mock whose answers take time leaves the clock to its owner: `ServerWorld.at` tells it the time, `take` gives what is due, and `wait` says when to come back with `cmds.after`.

Live and Mock run the same contract, such as `accounts/model/samples/contract.blood`. A gallery can't show a flow that the live layer doesn't have.

## Folders

A feature has one folder, with a small package for each thing that may do something else:

- `features/accounts/model`: state, rules, the service, and its mock, test layer and contract
- `features/accounts/screens`: the screens
- `features/accounts/live`: the server's side, with the live layer

That the model doesn't draw and doesn't use what is above it is checked by `./b style`, from each `package.blood` and the tables in STRUCTURE.md. The compiler alone lets most of it pass. Files, processes and the network show in a function's `needs` row, wherever it is.

## The services

Accounts and server access exist. The others are a plan. A service of a list gives the whole state once, and then typed changes. If a server only hints that something changed, its live layer reads again and works out the change.

| Service | Asks | Hears |
|---|---|---|
| `model.accounts.Service` | find a tool, sign in, cancel, load, name and save keys, connect, stop a server | found, keys, sign-in needed or ended, connected, failed |
| Settings | read and save preferences | the preferences, saved or not |
| Files | choose a folder or files, open a link | what was chosen |
| `model.server.Service` | review, update or stop a server, answer its request | the report, or why not and the report |
| Workspace | list, select, pin, rename and order conversations, add a project | the lists once, then each change |
| Conversations | open, older, close | the conversation once, then new text and activity in order |
| Sending | send, stop, keep drafts | accepted with its conversation, refused with a reason, saved |
| Decisions | answer an approval or a question | what waits, and that it is settled |
| Changes | open a conversation's changes | files and their lines |

## Order

1. **Settings and files.** Small, and they show the same pattern without a server.
2. **Server access.** Done.
3. **Decisions and changes.** They read one conversation, and each has a screen of its own.
4. **Workspace.** Sidebar edits leave `live/desk`.
5. **Conversations and sending, together.** The largest step. `model.window.Effect`, `client/samples/driver.blood` and most of `live/desk` go. Do it after the server's new protocol is settled.

When it is done, `pkg/connection` holds only what several features need, and an app chooses between live and mock where it starts.

## What the language doesn't allow

- A trait method can't have `needs`. So `ui.App` can't carry a service: a window uses `Runner.next` or the `_with` forms, whose closures can, or its `on` provides a layer itself, as the tests of the form do.
- A stored closure can't use a service. So a command can't hold work to do later, and answers come back as messages.
- A function can't provide a layer to a closure it is given. So the lines that lend the data and take it back stand at each place that provides one.
- A layer can't take its own state by value and put it in a `Mutex` itself. It has to borrow one.
