# Writing a Pixelbook story

`./b pixelbook` has the pages of the app: its conversations, its sidebar, its settings. A control of the kit belongs in Miso UI instead, as a section in `apps/miso-ui/sections`. Each page is a story, and each story is one file: `apps/pixelbook/examples/<id>.blood`, with `_` for every `-`. To build a story, edit that file and add files of your own beside it. `apps/pixelbook/examples/wiring.blood` joins them to the window: a new story needs a line in `entries()`, `Live`, `LiveMsg` and each `match`, and one in `Live.draw_over` if it draws over the window. `apps/pixelbook/catalog/catalog.blood` arranges the navigator: put the story's ID into one of its `places()`, indented to list it under the story before it. A test in `apps/pixelbook/catalog/catalog_tests.blood` watches over it: “Every story has one place in the tree, and every place has a story”.

## What a story file has

Every file is `namespace pixelbook.examples.<name>` and has these public names.

| Name | What it is |
| --- | --- |
| `story() -> pixelbook.Story` | id, title, symbol, help, variants, keywords and frame style. |
| `enum Msg` | what can happen in an example |
| `struct State` | the state of one variant |
| `start(variant) -> State` | a new example. Opening the page and Reset both call it. |
| `example(s) -> pixelbook.Example<Msg>` | how the example sits on the page: widths, height, note, reset |
| `draw(s, p, area, mut v)` | draws into an open stack that is `area.w` wide. `area.h` is 0 when the content decides the height. |
| `on(mut s, move m, mut c, mut host)` | handles a message |
| `draw_over(s, p, mut v)` | optional: draws over the whole window, for menus, poppers and tips |

A page shows all variants at once. Each has a `State` of its own, so nothing one does reaches another.

## Stories to copy from

- `apps/pixelbook/examples/failure.blood` is the shortest that has everything: a story, messages, state, drawing and input.
- `apps/pixelbook/examples/context.blood` shows a part of the app on sample data, and `apps/pixelbook/examples/composer.blood` has more variants.
- `apps/pixelbook/examples/playback.blood` starts with a `first` message and waits with `c.after`.

A story's `symbol` is a `kit.Symbol`. One that isn't there yet goes into `pkg/kit/symbols/symbol.blood`, with the width of its image: the comment at the top says how.

## What the page does for you

- **Size.** The width stays between `min_w` and `max_w`. In less room, an example whose `min_w` is over 480 scrolls sideways. `size` fixes both sides. `height` is `.Fit`, `.Is(h)`, or `.Room { least, most }` for the height the window has left. An example that needs `.Fit` must open containers that hug their content. `kit.place` fills its parent and doesn't add height, so use it with a definite height.
- **Frames.** `.Card` has the dotted ground and padding. `.Window` is as wide as its example, rounds its corners and clips it: give it a definite height. `.Page` has no outline.
- **Reset.** With `resettable: true` the button and ⌘R call `start` again. Springs, fields and scroll positions start over as well. The reading position stays. To do something else, set `reset: .Some(msg)`.
- **Time.** `c.after(delay, msg)` works as everywhere. A message that arrives after a reset or on another page is dropped, so a chain of them stops by itself. Nothing tells an example that it is about to leave.
- **First display.** `first` is sent once, when 140 points or a third of the example are in view. It is sent again after a reset.
- **Feedback.** `host.report(text)` shows a line beside the title for 2.5 seconds. `host.announce(text)` has VoiceOver say it, and `host.open(url)` opens a web page or an address.
- **Focus and scrolling.** `host.at` is the node `draw` starts in. `c.focus(host.at.child("name").child("field"))` finds what `draw` made there, by the keys on the way. `kit.place` adds its key and `"at"`.
- **Toolbar choice.** `picker` puts a pop-up into the toolbar and sends its choice to every example on the page. The stress test has it as segments over the example.

## Look at it

```sh
./b check
./b test apps/pixelbook
./b pixelbook counter --light
./b hot pixelbook counter          # loads every saved change
./b pixelbook counter --shot counter
```

Use the keyboard on it too, and turn on Reduce Motion.

`./b pictures` compares every story with its approved picture. `./b pixelbook --review` saves every story and its named states to `build/pixelbook-review`, from a real window. Name stories to capture only those:

```sh
./b pixelbook --review composer approval
```
