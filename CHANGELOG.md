# Changelog

## Unreleased

- Remove the Swift Mac app. The Metal client in `blood-gpu` takes its place and doesn’t connect to a server yet. The downloads of 0.1.0 and 0.2.0 are gone. Installed copies keep working, without updates.
- Lil Code is now Miso. It installs as a separate app with a fresh profile. Lil Code won’t update to it, and its chats and settings stay where they are.
- Switch providers in Accounts while Miso checks for tools on your Mac.
- Save a reply about once a second while it’s being written instead of on every piece of text. If the server is killed, the last second of a reply can be lost.
- Save a conversation as one ordered history of messages, tool calls, plans and answered questions. Tool calls keep their command and exit code, or the file and the lines changed. `thread.read` returns `entries` instead of `items`, and `interaction.read` is gone. This version needs a new profile: it won’t open one from an earlier version, and leaves it untouched.
- Edit with the keys of Vim in Miso Code, in the Metal prototype: turn on Vim Mode in its settings. All modes, counts, registers, marks, macros, operators, text objects, searching with patterns, `ys`, `cs` and `ds` for what is around a text, the clipboard as `"+`, `gd` to a definition and Control-O back across files, and the command line with `:w`, `:q`, `:e`, `:s` and `:set` are there. A setting of its own lets `S` surround a selection.
- Read the whole workspace at once with `workspace.read`, then follow every change to it with `/v1/events?after=CURSOR` or `miso api events --after CURSOR` instead of reading again. It replaces the hints from `/v1/events`, which now needs a cursor. Without one, `miso api events` starts from now.
- Follow changes in the Mac app as they happen, so a reply appears while it’s written and conversations aren’t read again after every change.
- Start a prototype of the Mac app that draws its content with Metal, in the `blood-gpu` folder. It isn’t part of the release.
- Run the apps of the Metal prototype without a window with `./b drive`, and read, use and photograph them from the command line.
- Drag tabs and press buttons in the title bar without moving the window, in the Metal prototype.
- Add Miso UI, a window in the Metal prototype with every control of the UI kit on one page.
- Give each window the files that were chosen in its own panel when two windows ask at once, in the Metal prototype. One could get the other’s.
- Keep only the pages of the app in Pixelbook, in the order a person meets them, now that Miso UI has every control, in the Metal prototype.
- Show lists that are always open, long values in a form and the finer points of Markdown in Miso UI, in the Metal prototype.
- Open Settings in its own window from the examples of the Metal prototype’s gallery.
- Draw glass and sidebars in Metal too, with calmer glass that text is easy to read on, in the Metal prototype.
- Turn small glass buttons light or dark by what is under them, and dim large dark glass more over bright things, so their labels stay easy to read in the Metal prototype.
- Let a sent message fly from the composer to its bubble in the Metal prototype.
- Keep Page Up, Page Down, Home, End and the arrows from scrolling the page behind an open sheet in the Metal prototype.
- Page through the preview of a file with the keyboard, and copy the answer a menu was opened on after older messages arrive, in the Metal prototype.
- Extend a selection of text or code with Shift and the arrow keys in the Metal prototype.
- Zoom into an image from a conversation, also with a pinch, and move around in it, in the Metal prototype.
- Show changed files with line numbers, the colors of their language and the words that changed, in the Metal prototype.
- Take emoji and Korean words as macOS does when selecting and moving by word, the same in messages as in the editors, in the Metal prototype.
- Turn off the menu bar’s commands for a window while it shows a sheet in the Metal prototype.
- Let input methods use Shift, the arrows, Return, Escape, Tab and Control keys as in other Mac apps in the Metal prototype.
- Bring code back to its edge after a swipe sideways, also in a file that is too short to scroll down, in the Metal prototype.
- Match how scrolling settles on a direction and lets go of a stretched page to macOS in the Metal prototype.
- Let VoiceOver move between headings, and name every control, in the Metal prototype.
- Follow Reduce Transparency, Differentiate Without Color and Increase Contrast in the Metal prototype, and show which button has the keyboard.
- Let VoiceOver read finished answers, pin and archive from a row, and step through messages in the Metal prototype.
- Tell VoiceOver what kind of item a row is as well as its place in the list in the Metal prototype.
- Give headings their level on macOS 15 too, for VoiceOver in the Metal prototype.
- Let VoiceOver say what a control is and how it is set while it is off in the Metal prototype.
- Tell VoiceOver which rows and buttons are collapsed in the Metal prototype.
- Tell search fields and secret fields apart from other text fields for VoiceOver in the Metal prototype.
- Put the caret, the selection and the pointer where the letters are in one-line fields of the Metal prototype.
- Let assistive apps and input methods find, select and replace letters in one-line fields, in the Metal prototype.
- Select the text of a one-line field reached with Tab or opened for renaming, in the Metal prototype.
- Keep unfinished text of an input method when its one-line field is left, in the Metal prototype.
- Select in one-line fields by dragging, double-clicking and Shift-clicking, and drag the selected text, in the Metal prototype.
- Offer VoiceOver only the actions each control has, and let it resize panes, in the Metal prototype.
- Let VoiceOver read each button and each row of a menu once in the Metal prototype.
- Name buttons for VoiceOver by what they do, with their shortcut as help, in the Metal prototype.
- Offer VoiceOver a press only on rows that do something in the Metal prototype.
- Let VoiceOver make the pane on the right wider with its increment action in the Metal prototype.
- Show VoiceOver lists as the tables that macOS has, so that it can say a row's place, in the Metal prototype.
- Drop or paste images and text files into the composer of the Metal prototype, and drag or copy images out of it.
- Drop photos from Photos and attachments from Mail into the composer of the Metal prototype.
- Drop text and links into any text field of the Metal prototype.
- Drag selected text in the message field of the Metal prototype to move it, or copy it to other apps.
- Use shortcuts on non-Latin keyboards, your own text key bindings, Emoji & Symbols and Globe keys in the Metal prototype.
- Find commands by a few of their letters, with the ones you ran lately first, in the Metal prototype.
- Show two sets of icons in Miso UI: calm ones for trees, in gray and in color, and over 300 colorful ones for files and folders.
- Make, rename and delete files and folders in the explorer of Miso Code, with a right click or the keyboard, and undo it with Command-Z. Deleted ones go to the Trash.
- Close, open and quit in Miso Code also after a question about unsaved changes closed without an answer. It asks again.
- Undo the right step in the explorer of Miso Code when something else was renamed while a file was still being saved.
- Ask before Miso Code quits when its last settings couldn’t be saved or take too long.
- Fill the corners of rounded boxes up to their border, so no dark sliver shows beside a blurred bar, in the Metal prototype.
- Customize Miso Code in `settings.json`, for every project or in a project’s own `.miso/settings.json`: its look, the editor, Auto Save and what a save tidies. Other keys go into `keys.json`. Changes to the files show at once, in the Metal prototype.
- Go to where a name is defined in Miso Code with a Command-click or F12, and back and forward with Control-minus and Control-Shift-minus, in the Metal prototype. On the definition itself it lists the uses. It says when some files couldn’t be read.
- Keep the first lines of the functions, types and blocks around the top in sight while scrolling in Miso Code, in the Metal prototype.
- Open the settings of Miso Code in a window with Command-comma: search them, choose for yourself or for the project, give commands other keys, and open the files behind them, in the Metal prototype.
- Start Miso Git, a window on a repository with the panels and keys of Lazygit: files, branches, commits with their graph, stashes and changes. For now the repository is made up and no git runs, in the Metal prototype.
- See in Miso Git how much of what you discarded is still kept for Undo, and delete it with Empty Kept Files, in the Metal prototype.
- Keep a commit in Miso Git when you quit while its hooks still run, and ask before quitting on it. Say when what shows can be out of date, in the Metal prototype.
<<<<<<< HEAD
- Keep a new setting that follows a comment such as `/*/ size */` in `settings.json`, instead of writing it into the comment, in the Metal prototype.
=======
- Stage, unstage and discard single lines, ranges and whole changes from the diff in Miso Git, in the Metal prototype.
>>>>>>> f68a162b (Stage, unstage and discard single lines, ranges and whole changes from the diff in Miso Git)
- Let two apps save the same settings, drafts or keys at once without an error, and remove what a save left that was cut off, in the Metal prototype.
- Say so when an option of a command has nothing after it, so that `./b code --data` can’t open your own settings, in the Metal prototype.
- Write “1 GB” for a file of 999,999,999 bytes instead of “1000 MB”, in the Metal prototype.
- Ask again before Miso Code quits without your last settings if you chose Quit Anyway once and then stayed, in the Metal prototype.

## 0.2.0 · 2026-12-24

- Start typing as soon as you open the app. Connect your accounts once and choose Codex or Claude Code in the composer.
- Choose a project in New Thread or start without one. Set file access for each message.
- See conversations from connected accounts in one sidebar. Pin threads, drag them into sections, or group them by project or host.
- Scroll long replies while typing. Markdown tables now wrap text, and selection highlights line up with the text.
- **Breaking change** — The app starts with a fresh profile. Reconnect accounts and add projects again.

## 0.1.0 · 2026-12-19

- Released the first Apple silicon preview with a bundled local server and signed updates.
- Chat with Codex or Claude Code, review proposed edits and commands, and reopen saved drafts.
