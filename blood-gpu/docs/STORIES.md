# Writing a Pixelbook story

`./b pixelbook` has the same pages as the Swift Pixelbook in `macos/Sources/Pixelbook`. Each page is a story, and each story is one file: `apps/pixelbook/examples/<id>.blood`, with `_` for every `-`. To build a story, edit that file and add files of your own beside it. `examples/wiring.blood` joins them to the window: a new story needs a line in `entries()`, `Live`, `LiveMsg` and each `match`, and one in `Live.draw_over` if it draws over the window. `catalog/catalog.blood` arranges the navigator: put the story's ID into one of its `places()`, indented to list it under the story before it. A test fails for a story without a place.

## What a story file has

Every file is `namespace pixelbook.examples.<name>` and has these public names.

| Name | What it is |
| --- | --- |
| `story() -> pixelbook.Story` | id, title, symbol, help, variants, keywords and frame style. These are filled in from Swift. |
| `enum Msg` | what can happen in an example |
| `struct State` | the state of one variant |
| `start(variant) -> State` | a new example. Opening the page and Reset both call it. |
| `example(s) -> pixelbook.Example<Msg>` | how the example sits on the page: widths, height, note, source, reset |
| `draw(s, p, area, mut v)` | draws into an open stack that is `area.w` wide. `area.h` is 0 when the content decides the height. |
| `on(mut s, move m, mut c, mut host)` | handles a message |
| `draw_over(s, p, mut v)` | optional: draws over the whole window, for menus, poppers and tips |

A page shows all variants at once. Each has a `State` of its own, so nothing one does reaches another.

## A full example

```blood
/// Counter: a button that counts.
namespace pixelbook.examples.counter

pub fn story() -> pixelbook.Story {
    pixelbook.Story {
        id: "counter", title: "Counter", symbol: "number"
        help: "Click the button. Reset starts again."
        variants: ["From zero", "From ten"]
    }
}

pub enum Msg { Begin, Add, Tick }

pub struct State { count: u64, seconds: u64 = 0 }

pub fn start(variant: u64) -> State { State { count: variant * 10 } }

pub fn example(s: State) -> pixelbook.Example<Msg> {
    pixelbook.Example {
        min_w: 240.0, max_w: 420.0, height: .Is(60.0), resettable: true, first: .Some(.Begin)
        source: .Some(pixelbook.Source { text: SOURCE.clone() })
    }
}

pub fn draw(s: State, p: kit.Palette, area: ui.Size, mut v: ui.View<Msg>) {
    kit.place(mut v, "button", ui.Rect.new(0.0, 0.0, 120.0, 28.0)) { mut v =>
        kit.button(mut v, "add", "Count: ${s.count}", kit.Button { size: .Large }, p, .Add)
    }
    let small = kit.Text.Caption.font()
    pixelbook.label(mut v, "time", "Open for ${s.seconds} s", 0.0, 38.0, area.w, small, p.secondary)
}

pub fn on(mut s: State, move m: Msg, mut c: ui.Cmds<Msg>, mut host: pixelbook.Host) {
    match move m {
        .Begin => c.after(std.time.millis(1000), .Tick)
        .Add => {
            s.count += 1
            host.report("Count ${s.count}")
        }
        .Tick => {
            s.seconds += 1
            c.after(std.time.millis(1000), .Tick)
        }
    }
}

const SOURCE: str = """
let button = ActionButton("Count: 0")
"""
```

`surfaces.blood`, `divider.blood` and `markdown.blood` are finished stories to copy from.

## What the page does for you

- **Size.** The width stays between `min_w` and `max_w`. In less room, an example whose `min_w` is over 480 scrolls sideways. `size` fixes both sides. `height` is `.Fit`, `.Is(h)`, or `.Room { least, most }` for the height the window has left. An example that needs `.Fit` must open containers that hug their content. `kit.place` fills its parent and doesn't add height, so use it with a definite height.
- **Frames.** `.Card` has the dotted ground and padding. `.Window` is as wide as its example, rounds its corners and clips it: give it a definite height. `.Page` has no outline.
- **Reset.** With `resettable: true` the button and ⌘R call `start` again. Springs, fields and scroll positions start over as well. The code and the reading position stay. To do something else, set `reset: .Some(msg)`.
- **Time.** `c.after(delay, msg)` works as everywhere. A message that arrives after a reset or on another page is dropped, so a chain of them stops by itself. Nothing tells an example that it is about to leave.
- **First display.** `first` is sent once, when 140 points or a third of the example are in view. It is sent again after a reset.
- **Feedback.** `host.report(text)` shows a line beside the title for 2.5 seconds. `host.announce(text)` has VoiceOver say it, and `host.open(url)` opens a web page or an address.
- **Focus and scrolling.** `host.at` is the node `draw` starts in. `c.focus(host.at.child("name").child("field"))` finds what `draw` made there, by the keys on the way. `kit.place` adds its key and `"at"`.
- **Source.** `source` is read once when the page opens. Copy the text from the Swift Pixelbook word for word. A `$` is written `$$` and a `\` is written `\\`. A long excerpt folds behind "Show code" unless `folds` is false.
- **Toolbar choice.** `picker` puts a pop-up into the toolbar and sends its choice to every example on the page. The stress test has it as segments over the example.
- **Native panes.** Materials (`v.material`) and Liquid Glass (`v.glass_panel`) need a number that nothing else on the page uses. Count from `pixelbook.NATIVE`, with other numbers for each variant. A material lies under everything Metal draws, so leave what is over it without a background, and give it the corners it has to round. Glass lies over the page: it isn't covered by the toolbar when it scrolls there.

## Look at it

```sh
./b check
./b test pixelbook
./b pixelbook counter --light
./b hot pixelbook counter          # loads every saved change
./b pixelbook counter --shot counter
```

Use the keyboard on it too, and turn on Reduce Motion.

## Compare it with Swift

`./b pixelbook --review` saves every story and its named states to `build/pixelbook-review`. The names, the window and the order are those of `pixelbook --review` in `macos/`, which saves to `macos/.build/pixelbook-review`. Name stories to capture only those.

```sh
./b pixelbook --review divider surfaces
scripts/beside.sh ../macos/.build/pixelbook-review divider surfaces
```

The sheet has ours on the left. Swift draws its pictures without a screen, so some differences aren't real: its window buttons are gray, its toolbar titles are faded, glass is missing, and materials have none of the desktop's color. Compare sizes, positions, wording and the colors of the content.
