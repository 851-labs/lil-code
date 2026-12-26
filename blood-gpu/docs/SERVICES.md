# Services

A screen asks for things in the words of the app: find this tool, sign in, connect. A **service** lists what can be asked and what can come back. A **layer** does it. The compiler knows which services a function uses, because its `needs` row names them, and refuses a call that nobody provided a layer for.

Accounts, server access, settings, files, the edits of the sidebar, answers to approvals and questions, conversations, changed files, sending, and where a window goes are built this way.

A package’s name is its path, so `chat.accounts.Service` is in `apps/chat/accounts`, its samples are in `samples` there, and its live layer is `chat.accounts.live`, in `live`.

## The shape

The loop of a part stays as [STRUCTURE.md](STRUCTURE.md) has it: `State`, `Msg`, `on`, `draw`, `Out`. There are no controllers. In the terms of MVVM, `State` with `on` is the view model, `draw` is the view, and the service is what the view model talks to.

1. `on` calls the service. The call returns a `core.Ticket` at once, and never waits.
2. The owner of the part calls `Service.take()` when there may be news, and gives each answer to the part's `hear`.
3. `hear` drops an answer whose ticket the state no longer waits for.
4. An owner that lets a part go calls its `close`, which ends what must not run on, and keeps calling `take()`. Answers that nobody takes stay where they are.
5. `Out` is only for what the owner alone can do, such as closing the form.

`draw` has no `needs`, so it can't call a service. That is checked, not agreed.

To see one whole path, read these in order: `apps/chat/accounts/service.blood` (the contract), `AccountSetup.perform` and `hear` in `apps/chat/accounts/account_setup.blood`, and `on` in `apps/pixelbook/examples/account_setup.blood`, which provides the mock around the same form that an app will show.

## Three layers

| Layer | Where | What it does |
|---|---|---|
| Live | `layer.blood` in the feature's `live`, or in `apps/chat/desk` if it only follows the connection | Turns calls into jobs for a worker of its own, and the answers into the app's events. Only live packages know the server's protocol |
| Mock | `samples` in the feature | A small believable world, for the galleries |
| Test | `samples` in the feature | Notes each call, and answers what the test says |

Each layer borrows its data from whoever provides it, inside a `Mutex`. So every example in Pixelbook has a world of its own, and Reset starts it again. A mock whose answers take time leaves the clock to its owner: `ServerWorld.at` tells it the time, `take` gives what is due, and `wait` says when to come back with `cmds.after`.

A layer can also own its data: it takes it by value, `pub layer Own(move start: Notes): Pad`, and its first line puts it in a lock of its own, `let held: Mutex<Notes> = std.sync.Mutex.new(move start)`. One such layer can give several services over the same data. That fits an app that never needs the data back. Whoever takes it back or starts again, as galleries and tests do, lends it. The live layers of `code.project`, `settings`, `file_explorer.browser` and `file_explorer.views` do it. What the app itself asks them, whether an answer is on its way and whether the last saves are done, is a small service of its own beside them, `Works`, which no window has in its `needs` row.

Live and Mock run the same contract, such as `apps/chat/accounts/samples/contract.blood`. A gallery can't show a flow that the live layer doesn't have.

## What waits between threads

One rule for every channel and every list that one thread fills and another empties:

1. It has a bound, and a line beside it says what happens when it is full. Where a list can't have one, that line says why it stays short.
2. A channel that hands something over, such as the end of a line, has room for just that.
3. Of a state, only the newest waits: it replaces or joins what nobody took yet. The channel is then a bell with room for one, and the state is in a lock.
4. Work that needs an answer is never dropped without a word. A background task waits for room. The thread that draws never waits: a job that finds no room is answered as one that never went out.
5. Whoever makes a channel closes it, and cancelling a task ends its wait for room.

A lock is never held while a file is read, a program runs or a server answers. Copy out what that needs, do it, and take the lock again. `apps/chat/connection/link/notes.blood` and `apps/code/definitions/live/room.blood` are examples of both.

The live layer of `file_explorer.browser` doesn't follow this yet.

## The services

A `needs` row says what a function can do, so what reads, what changes and what deletes for good are services of their own in `file_explorer.browser` and `code.project`. The five layers of the browser over one world share their tickets, and two worlds can run beside each other. The project has one layer that gives all five of its services.

A service of a list gives the whole state once, and then typed changes. The connection reads the workspace once and follows the server's stream of changes for every feature, so the live layers of the sidebar, of conversations, of decisions, of changes and of sending have no worker of their own. Drafts have a worker, `chat.drafts.live`, but no service: only the desk asks for them, and a gallery has no disk.

| Service | Asks | Hears |
|---|---|---|
| `chat.accounts.Service` | find a tool, sign in, cancel, load, name and save keys, connect, stop a server | found, keys, sign-in needed or ended, connected, failed |
| `settings.Service` | follow the files with settings and keys, change entries of one, replace its text | the text of a file, also when another program wrote it, or why a change failed |
| `chat.files.Service` | choose a folder or files, open a link | what was chosen |
| `code.project.Look` | open a project folder, list and read in it, the names of its files. It only reads | entries, texts, names, or why not |
| `code.project.Write` | save, rename and make in it, put something back from the Trash | saved, moved, made, restored, or why not |
| `code.project.Trash` | delete in it, into the Trash | trashed, or why not |
| `code.project.Recents` | the projects opened last, and take one off the list | the list |
| `code.project.News` | everything that the four above answer, and what other programs change, once a turn | |
| `code.definitions.Service` | read a project's code, what a name in it means, where it is used | the places, and whether it can only be those |
| `file_explorer.browser.Folders` | look at any folder, the Trash or a search, find out about a file, the side bar. It only reads | items in pieces and in order, news of them, sizes, details, places |
| `file_explorer.browser.Jobs` | copy, move, rename, trash, put back, tag, and take a job back | how far a job is, its questions and its end |
| `file_explorer.browser.Erase` | empty the Trash, delete for good what an alert named | the same, without questions |
| `file_explorer.browser.Opener` | open files, eject a disk, choose the favorites | opened, ejected, or why not |
| `file_explorer.browser.News` | everything that the four above answer, once a turn | |
| `git.repository.Look` | open a repository, its files, branches, commits, stashes and patches. It only reads | one answer each, and `Moved` when something changes |
| `git.repository.Stage`, `Record`, `Names`, `Shelf` | put changes in the index, commit them, make and check out branches and tags, stash. None of it loses work | done, or why not |
| `git.repository.Lose` | give up the changes, the stash, the branch or the tag that an alert named, and bring it back | done, with what brings it back |
| `git.repository.News` | everything that the six above answer, once a turn, and each command that git ran | |
| `file_explorer.views.Service` | how a place is shown, keep another view for it, the usual one | the kept views were read, or can't be saved |
| `file_explorer.outside.QuickLook` | show files, other files, close | an arrow pressed there, the file it went to, its end |
| `file_explorer.outside.Clipboard` | copy files, find out whether there are some to paste, and which | |
| `file_explorer.outside.Drags` | lift files off a window | how each drag ended |
| `file_explorer.outside.Sharing` | offer the ways to share files | whether one was chosen |
| `file_explorer.pictures.Service` | where pictures of files come from | the source, which every picture names when it is drawn |
| `chat.server.Service` | review, update or stop a server, answer its request | the report, or why not and the report |
| `chat.sidebar.Service` | pin, rename, order and archive conversations, make sections | the lists whenever they change, and whether an edit was taken |
| `chat.conversation.Service` | follow the conversations that windows show, read older messages | each conversation once, then new text and activity in order |
| `chat.sending.Service` | send a message, stop a turn | accepted with its conversation, or refused with a reason |
| `chat.places.Service` | where a conversation belongs, add a folder as a project | its project and account, the new project, or why not |
| `chat.decisions.Service` | answer an approval or a question | settled, or why not. What waits comes with its conversation |
| `chat.changes.Service` | follow the conversations that windows show | the files each one changed, whenever that is news |

## An app on a server

No app does this yet. Galleries provide the mocks. An app that shows a real server provides the live layers where it starts:

1. **Lines.** `chat.connection.link.pair()` and `chat.connection.link.serve` are the one connection. `chat.accounts.live`, `chat.drafts.live`, `chat.places.live`, `settings.files`, `chat.files.live`, `chat.server.live`, `code.project.live`, `code.definitions.live` and `file_explorer.browser.live` each have a `line()`, a `worker.Line`, and a `serve` that runs in the background. `worker.Wake.ring` comes from those threads, and tells the app's thread to look. `chat.desk.Lines` holds the four that the desk uses.
2. **Links.** `chat.desk.Links.new(lines)` holds what the services of changes, conversations, decisions, places, sending and the sidebar know. Lend each through its layer. Those of accounts, settings, files, server and project are made one by one, each in a `Mutex`: `AccountsLink.new`, `FilesLink.new`, `ServerLink.new` and so on. The program that opens links is `chat.files.live.OPEN`.
3. **State for all windows.** One `Desk.new`, one `chat.sidebar.Lists`, one `chat.conversation.Transcripts`, one `chat.changes.Reviews.new`. The app's own settings are one `Kept.load`, which hears its service with `Kept.hear` and saves with `Kept.save`.

**When it wakes**

1. Call `Links.take`, which passes the updates of the connection on to all of them, and give every `News` to `Desk.hear`. Run its errands with `Lines.run`, and carry out its deliveries.
2. Call `take()` of every service, and pass on what comes:

| Heard from | Goes to |
|---|---|
| Decisions, sending, places | Every window, as `Decided`, `Sent` and `Placed`. Each knows its own ticket |
| Conversations, changes | `Transcripts.hear` and `Reviews.hear`, and never a window. Show the windows with that conversation again |
| The sidebar | `Lists.hear`. Show every window again. The ticket of a refused edit belongs to the window that asked, which says `chat.sidebar.NOT_ARRANGED` with `Sidebar.say` |
| Accounts, settings, files, server, project | The part that asked |

3. Call `Links.run`, which has the connection do what the services asked for. Do that after every call of a service too. Show each of `FilesLink.panels()`, and give the paths to `FilesLink.chose`.

**When a window opens:** `Desk.open` gives its ID and `chat.desk.new_app` its state. `Desk.bind` puts in the drafts that a delivery brings. `Desk.reopen` is for unsent text of a window that was closed, if `Desk.can_reopen`. When it closes, run the errands of `Desk.close`.

**When a window is shown:** call `Desk.show`, run its errands, set `ConnectedState.transcript` and `ConnectedState.changes` of the selected conversation from `Transcripts.of` and `Reviews.of`, and then call `App.apply`. The desk leaves both empty. After each `show` and `close`, give `Desk.open_threads()` to `Transcripts.follow` and `Reviews.follow`. When a window comes to the front, run the errands of `Desk.front`, which ask for its branches again. After an action, `chat.desk.changes_view` says whether to show the window again.

**When a window wants something,** give each effect to `Desk.handle` first, and run its errands before anything else, so that drafts are saved before a message goes. What it returns as `rest` is for a service:

| Effect | Call |
|---|---|
| `Post`, `Decide`, `Find` | `app.sending.post`, `app.decisions.settle`, `app.places.find` |
| `AddFolder` | `chat.files.Service.choose`, and `app.places.picked` with the answer, also when it was cancelled |
| `Send(.Organize(edit))` | `Lists.arrange` |

Older messages come from `chat.conversation.Service.older`. No screen asks for them yet.

**The accounts form** can ask for a guide: open `LocalProvider.installation_guide` with `chat.files.Service`. When it has connected an account, call `Desk.use_account`, and when it goes away, `AccountSetup.close`.

**When the app quits:** close every window and run the errands. Wait with `chat.drafts.live.Line.settle` and `chat.accounts.live.Line.settle` until what was asked is done, and then close the links with `Links.close` and every line.

## What the language doesn't allow

- A trait method can't have `needs`. So `ui.App` can't carry a service: a window uses `Runner.next` or the `_with` forms, whose closures can, or its `on` provides a layer itself, as the tests of the form do.
- A stored closure can't use a service. So a command can't hold work to do later, and answers come back as messages.
- A function can't provide a layer to a closure it is given. So where a layer borrows, the lines that lend the data and take it back stand at each place that provides one.

## The real Trash

`disk.MacTrash` moves files to the Trash of whoever runs the program, and `--home` doesn't change that. **A window of Miso Code uses it**: Delete there moves real files to the real Trash. In the File Explorer only `file_explorer.browser.live.serve` provides it, which no app calls.

It has no test, and nobody may try it, not even with files on a disk image: if macOS refuses the image's own Trash, the files could land in the person's. Tests and apps without a window use `disk.BoxTrash`, a folder of their own.

A test would need one of these, and which one is for the owner to decide:

- a macOS user of its own, whose Trash is empty
- a virtual machine
- an image with a Trash of its own, once it is certain that a refusal can't end in the person's Trash

It would check that the path that comes back is on the volume where the file was, that nothing is overwritten there, and that Put Back finds the file again.
