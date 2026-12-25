# Blood client: plan and conventions

A second look at the macOS client: the same interface as `macos/`, written in Blood, drawn by AppKit. The Swift sources are the specification. Match their layout numbers, colors, wording, behavior and accessibility. When Swift and this file disagree about how something looks or behaves, Swift wins.

What we want to learn: how the code reads, how fast the edit loop is and how long builds take.

## Packages

| Folder | What it holds | Ported from |
|---|---|---|
| `pkg/objc/` | Blood's Objective-C package, vendored | |
| `pkg/mac/` | AppKit bindings, classes, callbacks, view state | |
| `pkg/kit/` | Our controls | `macos/Packages/LilCodeUI` |
| `pkg/text/` | Markdown and source highlighting. No AppKit | `MarkdownBlocks`, `SourceHighlights` |
| `pkg/model/` | Conversations, drafts, sidebar, accounts, the simulated client. No AppKit | `LilCodeClient` models, `LilCodeFixtures` |
| `pkg/live/` | The local service, HTTP and events. No AppKit | `LilCodeSDK`, `LilCodeLive` |
| `pkg/client/` | The app's views | `LilCodeClient` views |
| `apps/pixelbook/` | The gallery | `Pixelbook` |
| `apps/lil-code/` | `main` | `LilCodeApp` |

Dependencies point up this table only. `text`, `model` and `live` never mention `mac`.

Programs go in `apps/` and what they share goes in `pkg/`, as in Blood's own repository. Inside a package, a folder holds one part of the interface, such as `pkg/client/composer`. Folders don't change a file's namespace, so moving a file changes no code.

## Names

Port names one to one, so that nobody has to look them up. Swift's `final class ComboBox` in `ComboBox.swift` becomes `pub struct ComboBox` in `pkg/kit/controls/combo_box.blood`, made with `ComboBox.new(…)`. `setItems(_:)` becomes `ComboBox.set_items(b, …)`. A closure property such as `var select: (Int) -> Void` becomes `ComboBox.on_select(b, block)`.

## Views

A component is a small `Copy` struct with a `pub view` and, if it helps, the child views it moves around. Fields hold the exact class: `pub view: mac.Of<mac.NSButton>`. Its state lives with the view: `view.put(State { … })` once, `let s: mac.Ref<State> = view.me()` afterwards. `pkg/kit/controls/action_button.blood` is the model to copy.

- **Types:** `mac.Of<C>` is an object whose class is `C` or a subclass, `mac.ClassOf<C>` a class, `mac.Of<mac.Any>` anything. `.as_view()` and its like go up. `.cast(mac.NSTextField.class_())` goes down, asks the object and gives an `Option`. There is no cast without a check. A public function that takes any view is generic: `fn place<V: mac.IsNSView>(view: mac.Of<V>, …)`. Options and enums are types too: `a.with(b)`, `a.has(b)`, and `==` instead of `match`. Named extras are constants such as `mac.Key<mac.NSColor> { name: c"fill" }`.

- **State:** `me.get()` copies the state out. `me.edit { s => s.count += 1 }` changes it. Keep `read` and `edit` bodies to plain Blood. AppKit can call back into the same view, and a second borrow traps.
- **Callbacks that you keep:** `mac.Do.text() { id => … }` makes one, `view.call_text(…)` keeps it for the view's lifetime and returns a `CallText` to store in state and `run`. `Do.run`, `Do.index`, `Do.flag`, `Do.number`, `Do.view` and `Do.measure` work alike.
- **New classes:** only when AppKit asks for an override. Return `mac.known(c"LCName", mac.NSView.class_())` first, then `kit.surface_def` or `mac.define`, then `c.on_mouse_down(mac.OnView.mouse_down() { this, event => … })` and `c.done()`. The service is named after the parent class, so `this` has the right type. Call the parent with `mac.Super.…(this, own)`, where `let own = c.own`. Prefix class names with `LC`.
- **Containers:** `kit.surface()` with `kit.on_layout(view, …)` needs no class. Lay out with `kit.place` from the parent's bounds, as Swift does.
- **Ownership:** constructors return autoreleased objects. A superview keeps its subviews. Anything else that has to outlive the current event needs an owner: `view.own(object)`, or `view.hold(ref)` for a `Ref` made with `Ref.new`.
- **Bindings:** a selector is snake case, `addSubview:positioned:relativeTo:` is `add_subview_positioned_relative_to`. Text is `str` on both sides, and nil text is `""`. Classes give constructors, `mac.NSButton.init_with_frame(…)`. `grep` in `pkg/mac/gen/objects.blood` before writing anything by hand. If a class is missing, add it to `scripts/bindings/classes.txt`; a method to override goes in `overrides.txt`, a parent method to call in `super.txt`, a C function or a method with a block in `hand.txt`. Then run `scripts/bindings.sh`. If `pkg/mac/gen` conflicts in a rebase, rerun the script.

## Models

`model` is plain values. `Something.perform(mut m, action)` changes the model and returns effects as data. Views run the effects. That keeps every rule testable without a window.

## Checks

- `./b check` type-checks everything. `./b test` runs the tests, `./b lint` finds dead code.
- Tests cover rules and calculations. They run off the main thread, so views are checked by drawing them.
- `./b pixelbook --review [id …]` draws stories into `build/pixelbook-review`. Compare with the Swift drawing of the same story.
- `./b app --review` draws the app's main states into `build/review`.

## Blood, learned the hard way

- A closure must be written directly in the call that takes it. A block (`OnView.…`, `Do.…`) can't be made inside another closure's body: move that body into a named function.
- Blocks capture copyable values: `Of`, `Ref`, `Call…`, numbers, `str` with care. If the compiler reports "invalid BIR (rule 4)", put the text in a `Ref`.
- Blocks that take a struct write `move`: `mac.OnView.draw_rect() { this, move dirty => … }`.
- A block doesn't retain the objects it captures. That is fine for a callback that dies with the view. Delayed work takes its owner, `view.after(…)`, `view.later(…)` or `view.every(…)`, and does nothing once the owner is gone. Work that has to finish anyway names what it needs in `mac.after_keeping`.
- AppKit calls overrides while a view is being made, before `put`. Guard with `has_me()`.
- `[a, b]` is a fixed array. Write `let items: Vec<T> = [a, b]` to push to it or pass it on. `.Some(…)` and `.None` in a branch often need a declared type too.
- "No impl of the required trait for X" means that `X` lacks the method or is the wrong class. Look the method up in `pkg/mac/gen/objects.blood`: classes that declare it with another type have a variant such as `ca_layer_set_background_color`.
- `None` for a generic parameter and an array of them need a declared type.
- A string constant from a framework is a copy. Core Foundation compares some of them by address, such as the common run loop mode, and then nothing happens. Those need a binding of their own.
- A generated getter that returns a plain `Of` traps on nil. Give it an `Option` in `hand.txt` if Apple's header is wrong.
- A struct with a `Ref<T>` field is `Copy` only when `T` is. Keep the state behind `view.me()` instead.
- `build` can say only "the request is invalid" for code that `check` accepts. The function was too long: split it.
- A `match` guard can't bind: `.Waiting if x is .Some(y)` doesn't know `y`. Test it before or after the match.
- Pipe `check` through `head` with care: a failed build leaves the old program in `build/`.
- `./b guide`, `./b map --sig 'std.text.*'` and `./b show NAME` answer most questions. The longer reference is in `.toolchain/0.0.21/share/skill`.
