#!/usr/bin/env python3
"""Tests of style.py, which ./b style runs first. A small workspace that keeps every rule must pass, and in a copy with
one offence after the other each must be found, by its rule and in its package, and nothing else. The pinned compiler
maps and lints both, so this also notices when it words something in a new way.

A new rule needs both here: something close to it that is fine in GOOD, and an offence in BAD."""
import pathlib
import re
import subprocess
import sys
import tempfile

import engine_files
import reach
import style

REPOSITORY = style.ROOT
LONG = "a" * 121

GOOD = {
    "b": f'''#!/bin/sh
set -eu
root="{REPOSITORY}"
blood=$(sh "$root/scripts/toolchain.sh")
. "$root/scripts/compiler-env.sh"
cd "$(dirname "$0")"
case "$1" in
check) exec "$blood" "$@" ;;
esac
exec "$blood" "$@"
''',
    "workspace.blood": f'''Workspace {{
    members: ["apps/*", "pkg/*", "apps/one/*", "apps/one/notes/*", "apps/two/*"]
    toolchain: "{(REPOSITORY / "workspace.blood").read_text().split('toolchain: "')[1].split('"')[0]}"
}}
''',
    "README.md": '''[Structure](docs/STRUCTURE.md), `./b check`, `--loud NAME`, `MISO_QUIET=1` and `words.Word.of`.

```sh
./b check --loud a.txt   # `--never` and MISO_NEVER are only a remark
```
''',
    "scripts/run.sh": 'test "$1" = --loud && echo "$MISO_QUIET"\n',
    "docs/STRUCTURE.md": '''See `apps/one/main.blood`, in `apps/one`, and `apps/NAME/main.blood`.

| Package | What it is | Uses |
|---|---|---|
| `apps/one` | An app | `one.notes`, `one.notes.live`, `one.notes.screens`, `words` |
| `apps/two` | Another | `words` |
| `pkg/words` | Shared | nothing |
| `pkg/ui` | The engine | nothing |

| Package | Folders |
|---|---|
| `apps/one` | `above`, files, `below` |
| `apps/two` | files |
''',
    "docs/ENGINE.md": '''## Files that only we have

| File | What it does |
|---|---|
| `extra.blood` | more |

## The rest
''',
    "scripts/upstream-files.txt": "pkg/ui/package.blood\npkg/ui/ui.blood\n",
    "pkg/ui/package.blood": 'Package { name: "ui", caps: [] }\n',
    "pkg/ui/ui.blood": f"namespace ui\n\n// {LONG}\npub enum Side {{ Left, Right, Middle }}\n",
    "pkg/ui/extra.blood": "namespace ui\n\npub fn two() -> u64 { 2 }\n",
    "pkg/words/package.blood": 'Package { name: "words", caps: [] }\n',
    "pkg/words/words.blood": f'''namespace words

pub enum Tone {{ Calm, Loud, Odd }}
pub enum Fault {{ Gone, Full(u64) }}
pub struct Word {{ pub text: str, priv weight: u64 }}
pub fn Word.of(text: str) -> Word {{ Word {{ text: text.clone(), weight: 1 }} }}
pub fn Word.weight(w: Word) -> u64 {{ w.weight }}
pub fn prose() -> str {{ "{LONG}" }}
pub fn many(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64, h: u64) -> u64 {{ a + b + c + d + e + f + g + h }}
pub fn level(t: Tone, n: u64) -> u64 {{
    let by_tone: u64 = match t {{
        .Calm => 1
        .Loud | .Odd => 2
    }}
    let by_number: u64 = match n {{
        0 => 1
        _ => 2
    }}
    by_tone + by_number + helped()
}}
pub fn checked(n: u64) -> Result<u64, Fault> {{ if n > 3 {{ .Err(.Full(n)) }} else {{ .Ok(n) }} }}
pub fn is_plain(t: Tone) -> bool {{ !(t is .Odd) }}
pub fn first(t: Option<str>) -> u64 {{
    match t {{
        .Some(_) => 1
        _ => 0
    }}
}}
''',
    "pkg/words/help.blood": "namespace words\n\nfn helped() -> u64 { one() }\npriv fn one() -> u64 { 1 }\n",
    "pkg/words/words_tests.blood": '''namespace words

fn weighed(text: str) -> u64 { Word.of(text).weight() }
test "a word has a weight" {
    assert weighed("a") == 1
    for n in [1u64, 2] { if n > 1 { assert checked(n) is .Ok(_) } }
}
''',
    "apps/one/package.blood": '''Package {
    name: "one"
    caps: [.Fs]
    deps: [
        Dep { name: "one.notes" }, Dep { name: "one.notes.live", caps: [.Fs] }, Dep { name: "one.notes.screens" }
        Dep { name: "words" }
    ]
}
''',
    "apps/one/main.blood": '''namespace one.main

fn main() {
    let n = one.notes.Note { title: "a" }
    let _ = dbg(one.notes.screens.drawn(n))
    let _ = dbg(one.below.under())
    let _ = dbg("${words.level(.Calm, 1)}")
    provide { std.sys.SystemFs } { let _ = dbg("${one.notes.live.is_kept(n)}") }
}
''',
    "apps/one/above/above.blood": "namespace one.above\n\npub fn over() -> str { one.below.under() }\n",
    "apps/one/below/below.blood": '''namespace one.below

priv enum Role { Normal, Destructive }
priv enum Answer { Drop(u64), Clear, Told(Kind) }
priv enum Kind { All, One(u64) }
priv struct Alert {}
priv fn Alert.button(a: Alert, text: str, role: Role, to: Answer) -> str { "$text ${role is .Normal} ${to is .Clear}" }
pub fn under() -> str {
    let a = Alert {}
    let some = a.button("Drop", .Destructive, .Drop(2))
    let one = a.button("Tell", .Normal, .Told(.One(2)))
    // It is for whatever is there by then.
    let all = a.button("Clear", .Destructive, .Clear)
    "$some $one $all"
}
''',
    "apps/one/notes/package.blood": 'Package { name: "one.notes", caps: [], deps: [Dep { name: "words" }] }\n',
    "apps/one/notes/notes.blood": '''namespace one.notes

pub struct Note { pub title: str }
pub fn Note.word(n: Note) -> words.Word { words.Word.of(n.title) }
''',
    "apps/one/notes/screens/package.blood":
        'Package { name: "one.notes.screens", caps: [], deps: [Dep { name: "one.notes" }] }\n',
    "apps/one/notes/screens/screens.blood": '''namespace one.notes.screens

pub fn drawn(n: one.notes.Note) -> str { n.title.clone() }
''',
    "apps/one/notes/live/package.blood":
        'Package { name: "one.notes.live", caps: [.Fs], deps: [Dep { name: "one.notes" }] }\n',
    "apps/one/notes/live/live.blood": '''namespace one.notes.live

pub fn is_kept(n: one.notes.Note) -> bool needs { std.sys.Fs } {
    // Whoever can't read it has no note either.
    std.sys.Fs.exists(n.title) ?? false
}
''',
    "apps/two/package.blood": 'Package { name: "two", caps: [], deps: [Dep { name: "words" }] }\n',
    "apps/two/main.blood": '''namespace two.main

fn main() { let _ = dbg("${words.level(.Loud, 0)} ${words.is_plain(.Odd)} ${words.first(.None)} ${words.prose()}") }
''',
}

# Each offence as (its rule, its package, words of what is said about it, the file, the text to put at its end). With
# `old` before that text, it takes the place of `old`.
BAD = [
    ("long", "pkg/words", "words.blood:", "pkg/words/words.blood", f"pub const {LONG}: u64 = 1\n"),
    ("long", "pkg/words", "help.blood:", "pkg/words/help.blood", f"// {LONG}\n"),
    ("params", "pkg/words", "too_many takes 9", "pkg/words/words.blood",
        "pub fn too_many(\n    a: u64, b: u64, c: u64\n    d: u64, e: u64, f: u64, g: u64, h: u64, i: u64\n) -> u64 {\n"
        "    a + b + c + d + e + f + g + h + i\n}\n"),
    ("lint", "pkg/words", "conditional_assert", "pkg/words/words_tests.blood",
        'test "a check: in a branch. words.b" { for n in [1u64, 2] { if n > 1 { assert checked(n) is .Ok(_) } } }\n'),
    ("lint", "pkg/words", "assertless_test", "pkg/words/words_tests.blood",
        'test "nothing is checked" { let _ = level(.Calm, 2) }\n'),
    ("lint", "pkg/words", "unused_local", "pkg/words/words.blood",
        "pub fn idle() -> u64 {\n    let rest: u64 = 1\n    2\n}\n"),
    ("lint", "apps/one/notes/live", "unused_needs", "apps/one/notes/live/live.blood",
        "pub fn asks_much() -> u64 needs { std.sys.Fs } { 1 }\n"),
    ("lint", "apps/one/notes/live", "unused_fails", "apps/one/notes/live/live.blood",
        "pub enum Lost { Once }\npub fn never_fails() -> u64 fails { Lost } { 1 }\n"),
    ("uses", "apps/one", "one/below uses apps/one/above", "apps/one/below/below.blood",
        "pub fn upwards() -> u64 { one.above.high() }\n"),
    ("uses", "apps/one", "no place for `aside`", "apps/one/main.blood",
        "pub fn sideways() -> u64 { one.aside.far() }\n"),
    ("uses", "apps/one", "lists `ghost`", "docs/STRUCTURE.md", ("`below` |", "`below`, `ghost` |")),
    ("uses", "apps/two", "doesn't name `ui`", "apps/two/main.blood", "pub fn engine() -> u64 { ui.two() }\n"),
    ("uses", "apps/two", "names `idle`", "apps/two/package.blood",
        ('Dep { name: "words" }', 'Dep { name: "words" }, Dep { name: "idle" }')),
    ("uses", "apps/two", "name different packages", "apps/two/package.blood", ""),
    ("uses", "pkg/words", "name different packages", "docs/STRUCTURE.md",
        ("| Shared | nothing |", "| Shared | `ui` |")),
    ("layers", "apps/one/notes", "is a model package and uses `one.notes.screens`", "apps/one/notes/package.blood",
        ('[Dep { name: "words" }', '[Dep { name: "words" }, Dep { name: "one.notes.screens" }')),
    ("layers", "apps/one/notes", "use each other: one.notes, one.notes.screens", "apps/one/notes/notes.blood",
        "pub fn Note.drawn(n: Note) -> str { one.notes.screens.drawn(n) }\n"),
    ("layers", "apps/one/notes", "`std.sys.Fs` belongs", "apps/one/notes/notes.blood",
        "pub fn reads() -> bool needs { std.sys.Fs } fails { std.sys.IoError } { std.sys.Fs.exists(\"a\")? }\n"),
    ("layers", "apps/one/notes", "`std.sys.Fs` belongs", "apps/one/notes/notes.blood", ""),
    ("layout", "pkg/idle", "only two needs it", "pkg/idle/package.blood", 'Package { name: "idle", caps: [] }\n'),
    ("layout", "pkg/misnamed", "is called `other`", "pkg/misnamed/package.blood",
        'Package { name: "other", caps: [] }\n'),
    ("layout", "pkg/misnamed", "no app needs it", "pkg/misnamed/package.blood", ""),
    ("layout", "apps/two", "which belongs to one", "apps/two/package.blood",
        ('"idle" }', '"idle" }, Dep { name: "one.notes" }')),
    ("layout", "apps/one/notes/deep", "only `screens` and `live`", "apps/one/notes/deep/package.blood",
        'Package { name: "one.notes.deep", caps: [] }\n'),
    ("layout", "strays", "packages are in", "strays/a.blood", "namespace strays\n"),
    ("cases", "pkg/words", "`!` before several cases", "pkg/words/words.blood",
        "pub fn is_calm(t: Tone) -> bool { !(t is .Loud | .Odd) }\n"),
    ("cases", "pkg/words", "`_` stands for cases of Tone", "pkg/words/words.blood",
        "pub fn rest(t: Tone) -> u64 {\n    match t {\n        .Calm => 1\n        _ => 2\n    }\n}\n"),
    ("cases", "pkg/words", "`other` stands for cases of Fault", "pkg/words/words.blood",
        "pub fn named(f: Fault) -> u64 { match f { .Full(n) => n, other => if other is .Gone { 1 } else { 2 } } }\n"),
    ("cases", "pkg/words", "a list of all cases of Tone", "pkg/words/words.blood",
        "pub fn tones() -> Vec<Tone> { [.Calm, .Loud, .Odd] }\n"),
    ("dropped", "apps/one/notes/live", "a failure is dropped", "apps/one/notes/live/live.blood",
        "\n\n\npub fn is_there(path: str) -> bool needs { std.sys.Fs } { std.sys.Fs.exists(path) ?? false }\n"),
    ("dropped", "apps/one/notes/live", "a failure is dropped", "apps/one/notes/live/live.blood",
        "\n\n\npub fn remove(path: str) needs { std.sys.Fs } { std.sys.Fs.remove(path) ?? () }\n"),
    ("asks", "apps/one", "doesn't say what the alert asked", "apps/one/below/below.blood",
        '\n\n\npub fn wipe() -> str { Alert {}.button("Clear", .Destructive, .Clear) }\n'),
    ("asks", "apps/one", "doesn't say what the alert asked", "apps/one/below/below.blood",
        '\n\n\npub fn tell() -> str { Alert {}.button("Tell", .Normal, .Told(.All)) }\n'),
    ("worded", "pkg/words", "only a sentence", "pkg/words/words.blood",
        'pub fn told(n: u64) -> Result<u64, str> { if n > 3 { .Err("full") } else { .Ok(n) } }\n'),
    ("bare", "pkg/words", "alone is used only in its file", "pkg/words/help.blood", "fn alone() -> u64 { 2 }\n"),
    ("bare", "pkg/words", "abroad is used by another package", "pkg/words/help.blood", "fn abroad() -> u64 { 2 }\n"),
    ("tests", "pkg/words", "has tried", "pkg/words/help.blood", 'test "it is tried" { assert tried() == 3 }\n'),
    ("fields", "pkg/words", "Open.a is open", "pkg/words/words.blood", "pub struct Open { a: u64, pub b: u64 }\n"),
    ("engine", "pkg/ui", "more.blood is ours alone", "pkg/ui/more.blood", "namespace ui\n"),
    ("engine", "pkg/ui", "ui.blood is upstream's too", "docs/ENGINE.md",
        ("| `extra.blood` |", "| `extra.blood`, `ui.blood`, `gone.blood` |")),
    ("engine", "pkg/ui", "gone.blood is gone", "docs/ENGINE.md", ""),
    ("docs", "docs", "there is no gone.blood", "docs/ENGINE.md", ""),
    ("docs", "docs", "there is no nowhere.blood", "docs/STRUCTURE.md", "\nSee `nowhere.blood`.\n"),
    ("docs", "docs", "there is no one/main.blood", "docs/STRUCTURE.md", "\nSee `one/main.blood`.\n"),
    ("docs", "docs", "there is no apps/three", "docs/STRUCTURE.md", "\nSee `apps/three`.\n"),
    ("docs", "docs", "there is no docs/GONE.md", "README.md", "\n[Gone](docs/GONE.md)\n"),
    ("docs", "docs", "./b has no dance", "README.md", "\n```sh\n./b dance\n```\n"),
    ("docs", "docs", "nothing takes --silent", "README.md", "\n`--silent` helps.\n"),
    ("docs", "docs", "nothing takes -AppleLoud", "README.md", "\n`-AppleLoud Always` too.\n"),
    ("docs", "docs", "nothing reads MISO_SILENT", "README.md", "\n`MISO_SILENT=1` too.\n"),
    ("docs", "docs", "nothing is called words.Word.weigh", "README.md", "\n`words.Word.weigh()` does it.\n"),
    ("docs", "docs", "nothing compiles this code", "docs/STRUCTURE.md", "\n```blood\nfn a() {}\n```\n"),
]
# What the offences above need around them.
AROUND = {
    "apps/one/above/above.blood": "pub fn high() -> u64 { 1 }\n",
    "apps/one/aside/aside.blood": "namespace one.aside\n\npub fn far() -> u64 { 1 }\n",
    "pkg/words/words_tests.blood": "fn tried() -> u64 { 3 }\n",
    "apps/two/main.blood": "pub fn others() -> u64 { words.abroad() + one.notes.Note { title: \"\" }.title.len() }\n",
    "pkg/idle/idle.blood": "namespace idle\n\npub fn one() -> u64 { 1 }\n",
    "pkg/misnamed/misnamed.blood": "namespace other\n",
    "apps/one/notes/deep/deep.blood": "namespace one.notes.deep\n",
}


def written(folder, files):
    for path, text in files.items():
        file = folder / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)
    (folder / "b").chmod(0o755)
    subprocess.run(["git", "init", "-q", folder], check=True)


def changed(files, changes):
    files = dict(files)
    for path, change in changes:
        if isinstance(change, tuple):
            assert files[path].count(change[0]) == 1, (path, change)
            files[path] = files[path].replace(*change)
        else:
            files[path] = files.get(path, "") + change
    return files


def findings(folder):
    """What style.py finds when `folder` is the repository, as (rule, package, message)."""
    folder = folder.resolve()
    style.ROOT = engine_files.ROOT = folder
    style.STRUCTURE = folder / "docs/STRUCTURE.md"
    engine_files.GUIDE = folder / "docs/ENGINE.md"
    engine_files.UPSTREAM = folder / "scripts/upstream-files.txt"
    style.GALLERIES, style.ALONE = {}, {"pkg/ui": "the engine"}
    style.KINDS = {"pkg/words": "model"}
    return [(rule, where, one) for (where, rule), all_ in style.findings(False).items() for one in all_]


# For the rule `reach`: an item, who uses it, and what is wrong with that. The compiler needs minutes to say who uses
# what, so here a table says it.
REACH = [
    ("pub fn T.f(t: T) {}", "a.T.f", {"pkg/b/b.blood"}, None),
    ("fn T.f(t: T) {}", "a.T.f", {"pkg/b/b.blood"}, "make it `pub`"),
    ("fn g() {}", "a.g", {"pkg/a/more.blood"}, None),
    ("pub fn g() {}", "a.g", {"pkg/a/more.blood"}, "leave out `pub`"),
    ("priv fn h() {}", "a.h", {"pkg/a/a.blood"}, None),
    ("fn h() {}", "a.h", {"pkg/a/a.blood"}, "make it `priv`"),
    ("priv fn i() {}", "a.i", set(), "take it out"),
]
# A caller in another package that the compiler names for two methods `look`, because it doesn't know whose it is.
CLAIMED = {"pkg/a/a.blood": "namespace a\n\nfn T.look(t: T) {}\n"}
CLAIMED_TOO = {"pkg/ui/ui.blood": "namespace ui\n\npub fn View.look(v: View) {}\n"}


def reach_mistakes():
    """What the rule `reach` says wrongly or not at all."""
    asked = reach.callers
    for item, name, files, words in REACH:
        reach.callers = lambda root, names: {name: {(file, "caller") for file in files}}
        package = lambda path: path.rsplit("/", 1)[0]
        sources = {"pkg/a/a.blood": f"namespace a\n\n{item}\n"}
        found = [line for _, line in reach.wrong(None, sources, package, lambda where: False)]
        if len(found) != bool(words) or (words and words not in found[0]):
            yield f"reach says {found} of `{item}`, not {words}"
    reach.callers = lambda root, names: {name: {("pkg/b/b.blood", "b.f")} for name in names}
    found = [line for _, line in reach.wrong(None, CLAIMED, package, lambda where: False, CLAIMED_TOO)]
    if found:
        yield f"reach says {found} of a caller that two methods claim"
    reach.callers = lambda root, names: {name: set() for name in names}
    waits = {"pkg/a/a.blood": "namespace a\n\npub fn T.go(t: T) {}\n\npub fn line() {}\n\npub fn T.stay(t: T) {}\n"}
    told = reach.promised("Call `T.go`. `a` has a `line()`.")
    found = [line for _, line in reach.wrong(None, waits, package, lambda where: False, told=told)]
    if len(found) != 1 or "T.stay" not in found[0]:
        yield f"reach says {found} where docs/SERVICES.md names T.go and line"
    reach.callers = asked


def main():
    wrong = list(reach_mistakes())
    with tempfile.TemporaryDirectory(prefix="miso-style-") as top:
        good, bad = pathlib.Path(top, "good"), pathlib.Path(top, "bad")
        written(good, GOOD)
        wrong += [f"found in what keeps the rules: {one}" for one in findings(good)]
        written(bad, changed(GOOD, [*((path, text) for *_, path, text in BAD), *AROUND.items()]))
        left = findings(bad)
    for rule, where, words, *_ in BAD:
        match = next((one for one in left if one[:2] == (rule, where) and words in one[2]), None)
        if match:
            left.remove(match)
        else:
            wrong.append(f"not found: {rule} in {where}: {words}")
    wrong += [f"found, and nothing in BAD says so: {one}" for one in left]
    rules = set(re.findall(r"^  ([a-z]+) {2,}\w", style.__doc__, re.M))
    wrong += [f"BAD has nothing for the rule {rule}" for rule in sorted(rules - {rule for rule, *_ in BAD} - {"reach"})]
    if wrong:
        sys.exit("\n".join(["style_tests: style.py doesn't find what it should", *wrong]))
    print(f"ok: style_tests, {len(BAD) + sum(bool(words) for *_, words in REACH)} offences found")


if __name__ == "__main__":
    main()
