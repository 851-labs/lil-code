#!/usr/bin/env python3
"""Checks what the compiler doesn't: ./b style. It fails when a package has more of these than
scripts/style-allowance.json lets it have:

  long     a line of code over 120 characters. Prose is left out: a line that fits once the words
           inside its strings are taken out (code in ${} counts), and the lines of a triple-quoted string.
  params   a function with more than 8 parameters
  lint     a warning of `blood lint`, or its advice about a `needs` or `fails` row that names too much. Its other
           advice doesn't count.
  uses     a package that uses another one without naming it in package.blood, or names one it doesn't
           use, or a folder that uses one above it or that
           isn't there. The order is in docs/STRUCTURE.md, and tests don't count.
  layers   packages that use each other in a circle, a model that uses anything but other models, a screen that
           names the live part, the live part that names a screen, or files, processes and the network anywhere
           but in the live part, the apps and the replays. The compiler lets all of it pass. Tests don't count.
  layout   a package whose name isn't its path, a package outside apps/ and pkg/, a package in the folder of an app that something else uses, or one in pkg/
           that fewer than two apps need. GALLERIES and ALONE have the exceptions.
  cases    a place that hides a new case of one of our enums: `!(x is .A | .B)`, a `_ =>` or `other =>` beside
           cases, and in a package a list of all the cases of an enum of three or more without values: derive
           `std.Variants` and use `values()`. Free are numbers, words, what the engine or the language names,
           the enums in PICKED, and a `match` on a pair, which isn't read yet. Names that both one of ours
           and one of the engine's have count as the engine's. Tests don't count.
  dropped  a failure that turns into nothing: `let _ = try`, `?? ()`, and a call of the system, of private_files or
           of the JSON reader whose failure becomes a value, `.None` or `continue`. `?`, `fail` and an outcome with a
           name, as in `?? return .Unreadable`, are fine. So is a comment that says why nothing is lost, on the line
           or one of the two above. Tests and samples don't count.
  asks     a button of an alert whose message says nothing about what the alert asked, such as `.Erase`. The alert
           stays open while other things happen, so its answer carries what it named, or the number of its question:
           `.Erase(files)`. `cancel` is the button that does nothing. So a comment is fine here too that says why it
           doesn't matter, like in `dropped`. Tests and samples don't count.
  worded   an error that is only a sentence, `Result<_, str>`: an enum says what happened
  bare     a function or constant with neither `pub` nor `priv` that no other file mentions, so it should be
           `priv`, or any such item that another package names in full, so it should be `pub`. A method called
           on a value isn't seen, nor a type that only its file names: others can still hold its values.
  reach    with --reach, which takes two minutes: a function, constant or type that nothing uses, or whose
           mark isn't what the compiler sees of its use: `pub` for what other packages use, their tests
           included, `priv` for what only its file uses, and neither for the rest. Of a type only a missing
           `pub` counts.
  tests    a file whose name doesn't end in `_tests.blood`, although it may have tests, that uses a function, constant
           or type which only such files have. `blood check` loads them and an app's build doesn't. A method called
           on a value isn't seen here, but ./b check sees it.
  fields   a field of a `pub struct` in a package with neither `pub` nor `priv`: any package can write it
  engine   a file of pkg/ui or pkg/abi that upstream lacks and docs/ENGINE.md doesn't list, or the other way
           round. Tests don't count.
  docs     a file, command, option, environment variable or name in the code that README.md or docs/ mentions and
           that doesn't exist, or a block of Blood code there, which nothing compiles: name a file instead

./b style --shrink lowers the allowance to what is left, for `reach` only with --reach. Nothing raises it.
"""
import collections
import json
import pathlib
import re
import subprocess
import sys

import doc_claims
import engine_files
import reach

ROOT = pathlib.Path(__file__).resolve().parent.parent
STRUCTURE = ROOT / "docs/STRUCTURE.md"
ALLOWANCE = ROOT / "scripts/style-allowance.json"
# The engine follows upstream.
NOT_OURS = ("pkg/ui/", "pkg/abi/")
WIDEST = 120
MOST_PARAMS = 8
TOPS = ("apps", "pkg")
# The gallery or the trials of an app may use that app's packages, and count as that app.
GALLERIES = {"pixelbook": "chat", "file-trial": "file-explorer"}
# What is in pkg/ although fewer than two apps need it, and why.
ALONE = {
    "pkg/appkit": "only the kit's tests use it",
    "pkg/file_icons": "a set of icons for any app, which Miso UI shows",
    "pkg/shell": "no app uses it yet",
}
# Enums of which a place picks a few, like numbers or words: a new one changes nothing for the others.
PICKED = {"HighlightRole", "Icon", "Key", "Language", "Symbol"}
# What a package is, where its folder doesn't say it. In an app, `screens` and `live` do, and any other is a model.
KINDS = {
    "pkg/core": "model", "pkg/settings": "model", "pkg/terminal": "model", "pkg/text": "model",
    "pkg/wording": "model",
    "apps/chat/chrome": "screens", "apps/chat/samples": "screens", "apps/chat/shortcuts": "screens",
    "apps/file-explorer/drags": "screens", "apps/file-explorer/pictures": "screens", "pkg/block": "screens",
    "pkg/brand": "screens",
    "pkg/interface_icons": "screens", "pkg/kit": "screens", "pkg/tree_icons": "screens", "pkg/ui": "screens",
    "apps/chat/connection": "live", "apps/chat/desk": "live", "pkg/bell": "live", "pkg/disk": "live", "pkg/private_files": "live",
    "pkg/settings/files": "live", "pkg/worker": "live",
}
MAY_USE = {"model": {"model"}, "screens": {"model", "screens"}, "live": {"model", "live"}}
# The lines of blood lint that count.
COUNTED = re.compile(r": (?:warning lint\[|advice lint\[(?:unused_needs|unused_fails)\])")
OUTSIDE = re.compile(r"\bstd\.sys\.(?:Fs|Net|Process|Host|(?:read|write)_\w+)\b|\bstd\.process\b|\bhttp\.\w+")


def ours(path):
    return path.startswith(tuple(f"{top}/" for top in TOPS)) and not path.startswith(NOT_OURS)


def package(path):
    """The package that a path belongs to: the nearest folder above it with a package.blood."""
    parts = path.split("/")
    for depth in range(min(len(parts), 5), 2, -1) if not path.startswith(NOT_OURS) else ():
        where = "/".join(parts[:depth])
        if (ROOT / where / "package.blood").is_file():
            return where
    return "/".join(parts[:2])


def in_feature(where):
    return where.startswith("apps/") and where.count("/") > 1


def is_app(where):
    return where.startswith("apps/") and where.count("/") == 1


def kind(where):
    last = where.split("/")[-1]
    if in_feature(where):
        return last if last in ("screens", "live") else KINDS.get(where, "model")
    return KINDS.get(where)


def manifests():
    """The package.blood of each package. The parts of ui count as ui."""
    files = sorted(file for top in TOPS for file in (ROOT / top).rglob("package.blood"))
    found = {file.parent.relative_to(ROOT).as_posix(): file for file in files}
    return {where: file for where, file in found.items() if where == package(where)}


def called(manifest):
    return re.search(r'\bname: "([\w.]+)"', re.sub(r"//.*", "", manifest.read_text()))[1]


def split(source):
    """The source without comments and without the words in strings, both as long as they were or
    shorter, and the numbers of the lines that lie inside a triple-quoted string."""
    out, inside, line, i = [], set(), 1, 0
    # What we are in: code (with its open braces), a string or a triple-quoted string.
    stack = [["code", 0]]
    while i < len(source):
        c, state = source[i], stack[-1]
        if c == "\n":
            line += 1
            if any(s[0] == '"""' for s in stack):
                inside.add(line)
            out.append(c)
            i += 1
        elif state[0] == "code":
            char = re.match(r"'(\\u\{[0-9A-Fa-f]+\}|\\.|[^\\'\n])'", source[i:i + 14]) if c == "'" else None
            raw = re.match(r'r(#*)".*?"\1', source[i:], re.S) if c == "r" and not source[i - 1:i].isalnum() else None
            if raw:
                out.append('""' + "\n" * raw[0].count("\n"))
                inside.update(range(line + 1, line + raw[0].count("\n") + 1))
                line += raw[0].count("\n")
                i += raw.end()
            elif source.startswith("//", i):
                end = source.find("\n", i)
                i = len(source) if end < 0 else end
            elif char:
                out.append("' '")
                i += char.end()
            elif c == '"':
                quote = '"""' if source.startswith('"""', i) else '"'
                stack.append([quote])
                out.append(quote)
                i += len(quote)
            else:
                if c == "{":
                    state[1] += 1
                elif c == "}":
                    state[1] -= 1
                    if state[1] < 0:
                        stack.pop()
                out.append(c)
                i += 1
        elif source.startswith(state[0], i):
            out.append(state[0])
            i += len(state[0])
            stack.pop()
        elif source.startswith("${", i):
            stack.append(["code", 0])
            out.append("${")
            i += 2
        elif c == "\\" and source[i + 1:i + 2] != "\n":
            i += 2
        else:
            i += 1
    return "".join(out), inside


def parameters(code):
    """Each function with its line and how many parameters it takes. The ones of a closure type don't count."""
    for m in re.finditer(r"^[ \t]*(?:@\w+(?:\([^)\n]*\))? )*(?:pub |priv )?fn ([\w.]+)", code, re.M):
        i, angle = m.end(), 0
        while i < len(code) and (angle > 0 or code[i] != "("):
            angle += {"<": 1, ">": -1}.get(code[i], 0)
            i += 1
        depth, count, start, closure = 0, 0, True, False
        while i < len(code):
            c = code[i]
            if c in "([{":
                depth += 1
            elif c in ")]}":
                depth -= 1
                if depth == 0:
                    break
            if c == "|" and depth == 1:
                closure = not closure
            if closure:
                pass
            elif depth == 1 and c in ",\n(":
                start = True
            elif start and depth == 1 and not c.isspace():
                count += 1
                start = False
            i += 1
        yield m[1], code.count("\n", 0, m.start()) + 1, count


def bare_items(sources):
    """The items with neither `pub` nor `priv` that should have one, by package. `sources` has the code by path."""
    wrong = collections.defaultdict(list)
    files, abroad = collections.Counter(), collections.defaultdict(set)
    for path, code in sources.items():
        files.update(set(re.findall(r"\w+", code)))
        for name in re.findall(r"\w+(?:\.\w+)+", code):
            parts = name.split(".")
            for end in range(2, len(parts) + 1):
                abroad[".".join(parts[:end])].add(package(path))
    item = re.compile(r"^(?:@\w+(?:\([^)\n]*\))? )*(?:linear )?(?:fn|struct|enum|const|type|trait) ([\w.]+)", re.M)
    for path, code in sources.items():
        if path.endswith("_tests.blood"):
            continue
        namespace = re.search(r"^namespace ([\w.]+)", code, re.M)
        for m in item.finditer(code):
            where = f"{path}:{code.count(chr(10), 0, m.start()) + 1}: {m[1]}"
            if m[1] == "main":
                continue
            if namespace and abroad[f"{namespace[1]}.{m[1]}"] - {package(path)}:
                wrong[package(path)].append(f"{where} is used by another package: make it `pub`")
            elif m[0].split()[-2] in ("fn", "const") and files[m[1].split(".")[-1]] == 1:
                wrong[package(path)].append(f"{where} is used only in its file: make it `priv`")
    return wrong


def namespace_of(code):
    found = re.search(r"^namespace ([\w.]+)", code, re.M)
    return found[1] if found else ""


def of_tests(sources):
    """The names that an app's code takes from files that its build leaves out, by package."""
    item = re.compile(r"^(?:@\w+(?:\([^)\n]*\))? )*(?:pub )?(?:linear )?(fn|struct|enum|const) (\w+)\b(?!\.)", re.M)
    wrong, kept, tests = collections.defaultdict(list), collections.defaultdict(set), collections.defaultdict(dict)
    for path, code in sources.items():
        for m in item.finditer(code):
            if path.endswith("_tests.blood"):
                tests[namespace_of(code)][m[2]] = m[1]
            else:
                kept[namespace_of(code)].add(m[2])
    # A bare word can be a local value, or a case of an enum.
    after = {"fn": r"\(", "const": r"\b", "struct": r"(?:\.| \{)", "enum": r"\."}
    for path, code in sources.items():
        if path.endswith("_tests.blood"):
            continue
        space = namespace_of(code)
        for name in sorted(tests[space].keys() - kept[space]):
            # The file's own parameter or local value of that name.
            if re.search(rf"(?<![\w.]){name}: |\blet (?:mut )?{name}\b", code):
                continue
            for m in re.finditer(rf"(?<![\w.]){name}{after[tests[space][name]]}", code):
                line = code.count("\n", 0, m.start()) + 1
                wrong[package(path)].append(f"{path}:{line}: only a _tests.blood file has {name}")
    return wrong


def bare_fields(path, code):
    """The fields of public structs that don't say whether other packages may use them."""
    code = code.replace("->", "  ")
    for m in re.finditer(r"\bpub struct (\w+)[^{;\n]*\{", code):
        depth, start, i = 0, True, m.end()
        while i < len(code) and (depth or code[i] != "}"):
            c = code[i]
            if start and not depth and (c.isalnum() or c == "_"):
                field = re.match(r"(\w+):", code[i:])
                if field:
                    where = f"{path}:{code.count(chr(10), 0, i) + 1}: {m[1]}.{field[1]}"
                    yield f"{where} is open to every package: make it `pub` or `priv`"
                start = False
            depth += {"(": 1, "[": 1, "{": 1, "<": 1, ")": -1, "]": -1, "}": -1, ">": -1}.get(c, 0)
            start = start or not depth and c in ",\n"
            i += 1


def enums(code):
    """The enums of a file as (name, its cases)."""
    for m in re.finditer(r"\benum (\w+)[^{;\n]*\{", code):
        cases, depth, i = [], 0, m.end()
        while i < len(code) and (depth or code[i] != "}"):
            case = re.match(r"[A-Z]\w*", code[i:i + 80]) if not depth and not code[i - 1].isalnum() else None
            if case:
                cases.append(case[0])
                i += case.end()
                continue
            depth += {"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(code[i], 0)
            i += 1
        yield m[1], frozenset(cases)


def matches(code):
    """The arms of each `match`, as (where its pattern starts, the pattern)."""
    for m in re.finditer(r"\bmatch\b(?! *[:=,)])", code):
        depth, i = 0, m.end()
        while i < len(code) and (depth or code[i] != "{"):
            depth += {"(": 1, "[": 1, ")": -1, "]": -1}.get(code[i], 0)
            i += 1
        arms, start, i = [], i + 1, i + 1
        while i < len(code) and (depth or code[i] != "}"):
            c = code[i]
            if not depth and code.startswith("=>", i):
                arms.append((start + len(code[start:i]) - len(code[start:i].lstrip()), code[start:i].strip()))
                i += 1
            # A pattern goes on in a line that starts with `|`.
            elif not depth and c in ",\n" and not re.match(r"\s*\|(?!\|)", code[i + 1:i + 200]):
                start = i + 1
            depth += {"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(c, 0)
            i += 1
        yield arms


def hidden_cases(path, code, known, foreign):
    """The places that would hide a new case of an enum. `known` has the cases of each of our enums, `foreign` those of
    the engine's and of the language. A `match` that fits one of those is left alone, and so are pairs."""
    for n, line in enumerate(code.split("\n")):
        if re.search(r"!\([^()]* is \.\w+(?:\([^()]*\))?(?: \|(?!\|)|(?: \|\|) [^()]* is \.)", line):
            yield f"{path}:{n + 1}: a `!` before several cases: match them all"
    for arms in matches(code):
        named = {name for _, pattern in arms for name in re.findall(r"(?:^|\| *|\s)\.([A-Z]\w*)", flat(pattern).split(" if ")[0])}
        if not named or any(named <= cases for cases in foreign):
            continue
        fits = sorted({name for name, cases in known if named <= cases} - PICKED)
        for at, pattern in arms:
            if fits and re.fullmatch(r"(?:move |mut )?(?:_|[a-z]\w*)", pattern):
                line = code.count("\n", 0, at) + 1
                yield f"{path}:{line}: `{pattern}` stands for cases of {' or '.join(fits[:3])}: name them"


# What can fail outside the app.
FALLIBLE = re.compile(r"\b(?:std\.sys\.(?:Fs|Net|Poll|Process|Random)\.\w+|std\.sys\.(?:(?:read|write)_|spawn)\w+|private_files\.\w+"
                      r"|std\.json\.decode(?:<[^()]*?>)?)\(")
# What comes after `??` or `=>` and still says what happened.
SAID = re.compile(r"\s*(?:fail\b|return (?:\.Err\b|\.(?!None\b)[A-Z])|\.(?!None\b)[A-Z]|\{|\?)")


def has_reason(lines, n):
    """Whether a comment in words is on line n, counted from 0, or on one of the two above."""
    for at in range(max(0, n - 2), n + 1):
        note = re.search(r"(?:^\s*|\s)//+(.*)", lines[at])
        if note and re.search(r"[A-Za-z’']+,? [A-Za-z’']+,? [A-Za-z’']+", note[1]):
            return True
    return False


def asks(path, source, code):
    """The buttons of alerts whose message names nothing, without a reason beside them."""
    lines = source.split("\n")
    for m in re.finditer(r"\.button\([^\n]*?,\s*\.(?:Normal|Destructive|Cancel),\s*(?:\.?\w+\()*\.\w+[)\s]*\)", code):
        n = code.count("\n", 0, m.start())
        if not has_reason(lines, n):
            yield f"{path}:{n + 1}: the button's message doesn't say what the alert asked: give it that, or the question's number"


def dropped(path, source, code):
    """The failures that turn into nothing without a reason beside them."""
    lines = source.split("\n")
    places = [m.start() for m in re.finditer(r"\blet _ = \(?try\b|\?\? \(\)", code)]
    places += [m.start() for m in re.finditer(r"\b(?:IoError|Nonzero) \{[^{}]*\} =>", code) if not SAID.match(code, m.end())]
    for m in FALLIBLE.finditer(code):
        at, deep = m.end(), 1
        while at < len(code) and deep:
            deep += {"(": 1, ")": -1}.get(code[at], 0)
            at += 1
        rest = re.compile(r"\s*\)*\s*\?\?").match(code, at)
        # A sentence is told. Text that can't be read as JSON gives nothing: that is what such a function is for.
        is_told = re.match(r'\s*return ""', code[rest.end():]) and re.search(r'\?\? return "\w', lines[code.count("\n", 0, at)]) if rest else False
        is_reader = m[0].startswith("std.json") and rest and code.startswith(" return .None", rest.end())
        if rest and not (SAID.match(code, rest.end()) or is_told or is_reader):
            places.append(rest.end())
    for n in sorted({code.count("\n", 0, at) for at in places}):
        if not has_reason(lines, n):
            yield f"{path}:{n + 1}: a failure is dropped: tell it, handle it, or say in a comment why nothing is lost"


def worded(path, code):
    for m in re.finditer(r"\bResult<[^;{}\n]*, str>", code):
        yield f"{path}:{code.count(chr(10), 0, m.start()) + 1}: an error that is only a sentence: use an enum"


def flat(pattern):
    """A pattern without what is inside its brackets."""
    while True:
        less = re.sub(r"\([^()]*\)|\{[^{}]*\}|\[[^\[\]]*\]", "", pattern)
        if less == pattern:
            return pattern
        pattern = less


def listed_cases(sources):
    """The lists that a new case of an enum would be missing from, as (path, message)."""
    enums = {}
    for code in sources.values():
        for m in re.finditer(r"\benum (\w+) \{([^{}()]*)\}", code):
            cases = frozenset(re.findall(r"\w+", re.sub(r"//.*", "", m[2])))
            if len(cases) > 2:
                enums[cases] = m[1]
    for path, code in sources.items():
        if is_app(package(path)) or path.endswith("_tests.blood"):
            continue
        for m in re.finditer(r"\[([\w.,\s]+)\]", code):
            cases = [name.split(".")[-1] for name in m[1].replace(",", " ").split()]
            name = enums.get(frozenset(cases))
            if name and len(set(cases)) == len(cases):
                line = code.count("\n", 0, m.start()) + 1
                yield path, f"{path}:{line}: a list of all cases of {name}: use `{name}.values()`"


def table(heading):
    """The rows of the table in docs/STRUCTURE.md whose second heading is `heading`, by package. Rows of one package add up."""
    rows, reading = {}, False
    for line in STRUCTURE.read_text().split("\n"):
        cells = [c.strip() for c in line.strip("|").split("|")] if line.startswith("|") else []
        if cells[:1] == ["Package"]:
            reading = heading in cells
        elif not cells:
            reading = False
        elif reading and cells[0].startswith("`"):
            name = cells[0].strip("`")
            rows[name] = f"{rows[name]}, {cells[-1]}" if name in rows else cells[-1]
    if not rows:
        sys.exit(f"style: no table with {heading} in {STRUCTURE.relative_to(ROOT)}")
    return rows


def names(cell):
    return re.findall(r"`([\w.-]+)`|\b(files)\b", cell)


def declared(manifest, field):
    """The packages of this workspace that a package.blood names in `field`. The parts of ui count as ui."""
    code = re.sub(r"//.*", "", manifest)
    listed = re.search(r"\b(?<!_)" + field + r": \[(.*?)\]\n|\b(?<!_)" + field + r": \[(.*?)\]", code + "\n", re.S)
    found = set()
    for dep in re.findall(r"Dep \{([^{}]*)\}", listed[0]) if listed else []:
        if "source:" not in dep:
            name = re.search(r'name: "([\w.]+)', dep)[1]
            found.add("ui" if name.startswith("ui.") else name)
    return found


def circles(used):
    """The packages that use each other, as lists of names."""
    def reach(start):
        seen, left = set(), [start]
        while left:
            for name in used.get(left.pop(), ()):
                if name not in seen:
                    seen.add(name)
                    left.append(name)
        return seen
    far = {name: reach(name) for name in used}
    return {tuple(sorted(n for n in far[name] if name in far.get(n, ()))) for name in far if name in far[name]}


def layout():
    """The packages that are in the wrong folder or have another name than their folder, by package."""
    wrong, files = collections.defaultdict(list), manifests()
    where_is = {called(file): where for where, file in files.items()}
    for where, file in files.items():
        name = where.split("/", 1)[1].replace("/", ".").replace("-", "_")
        if called(file) != name:
            wrong[where].append(f"{where} is called `{called(file)}`: its path makes it `{name}`")
        if where.startswith("apps/") and where.count("/") > 2 and where.split("/")[-1] not in ("screens", "live"):
            wrong[where].append(f"{where}: a feature has only `screens` and `live` in it, and its model beside them")
    for folder in sorted(ROOT.iterdir()):
        if folder.is_dir() and folder.name not in (*TOPS, "build") and not folder.name.startswith("."):
            if any(folder.rglob("*.blood")):
                wrong[folder.name].append(f"{folder.name}/: packages are in apps/APP or in pkg/")

    def app(where):
        name = where.split("/")[1] if where.startswith("apps/") else None
        return GALLERIES.get(name, name)

    users = collections.defaultdict(set)
    for where, manifest in files.items():
        text = manifest.read_text()
        # Who names a package that isn't there hears it from ./b check.
        deps, tests = (
            {where_is[name] for name in declared(text, field) if name in where_is} for field in ("deps", "test_deps")
        )
        for target in sorted(deps | tests):
            if app(target) not in (None, app(where)):
                wrong[where].append(f"{where} uses {target}, which belongs to {app(target)}")
        for target in deps:
            users[target].add(where)
    for where in files:
        if not where.startswith("pkg/"):
            continue
        apps, seen, left = set(), {where}, [where]
        while left:
            for user in users[left.pop()] - seen:
                seen.add(user)
                left.append(user)
                apps.add(app(user))
        apps = sorted(apps - {None})
        if len(apps) < 2 and where not in ALONE:
            only = f"only {apps[0]} needs it: move it to apps/{apps[0]}" if apps else "no app needs it"
            wrong[where].append(f"{where}: {only}, or say in ALONE why not")
        elif len(apps) > 1 and where in ALONE:
            wrong[where].append(f"{where}: {' and '.join(apps)} need it now: take it out of ALONE")
    for where in sorted(set(ALONE) - set(files)):
        wrong[where].append(f"{where}: ALONE names it, and it isn't there")
    return wrong


def is_plain(where, folder):
    """Whether a folder of a package only sorts files, and has no namespace of its own."""
    return all(
        f"\nnamespace {called(ROOT / where / 'package.blood')}\n" in "\n" + path.read_text()
        for path in (ROOT / where / folder).rglob("*.blood") if not path.name.endswith("_tests.blood")
    )


def uses():
    """What is wrong with who uses whom, by package and rule."""
    asked = subprocess.run(
        [ROOT / "b", "map", *TOPS, "--deps", "--json", "--limit", "100000"], capture_output=True, text=True
    )
    if asked.returncode:
        sys.exit(f"style: blood map did not run\n{(asked.stdout + asked.stderr)[-2000:]}")
    wrong, used = collections.defaultdict(list), collections.defaultdict(set)
    where_is = {called(file): where for where, file in manifests().items()}
    name_of = {where: name for name, where in where_is.items()}
    order = {where: [a or b for a, b in names(cell)] for where, cell in table("Folders").items()}
    for edge in json.loads(asked.stdout)["deps"]:
        source, target = edge["from"], edge["to"]
        if not ours(source + "/") or package(target) not in name_of:
            continue
        where = package(source)
        if package(target) != where:
            used[where].add(name_of[package(target)])
            continue
        if in_feature(where) and where not in order:
            continue
        folders = [(path.split("/") + ["files"])[where.count("/") + 1] for path in (source, target)]
        folders = ["files" if f not in order.get(where, []) and is_plain(where, f) else f for f in folders]
        missing = [f for f in folders if f not in order.get(where, [])]
        if missing:
            wrong[where].append(f"{where}: docs/STRUCTURE.md has no place for `{missing[0]}`")
        elif order[where].index(folders[0]) > order[where].index(folders[1]):
            wrong[where].append(f"{source} uses {target}, which is above it")
    for where, folders in order.items():
        for folder in folders:
            if not list((ROOT / where).glob("*.blood" if folder == "files" else f"{folder}/**/*.blood")):
                wrong[where].append(f"{where}: docs/STRUCTURE.md lists `{folder}`, which isn't there")
    listed = table("Uses")
    for where, manifest in manifests().items():
        if not ours(where + "/"):
            continue
        deps, tests = (declared(manifest.read_text(), field) for field in ("deps", "test_deps"))
        for name in sorted(used[where] - deps):
            wrong[where].append(f"{where}/package.blood doesn't name `{name}`, which it uses")
        for name in sorted(deps - used[where]):
            wrong[where].append(f"{where}/package.blood names `{name}`, which only its tests use, if anything")
        # A small package of a feature needs no row: its folder says what it may use.
        if in_feature(where) and where not in listed:
            continue
        if {a for a, _ in names(listed.get(where, ""))} != deps | tests:
            wrong[where].append(f"{where}: docs/STRUCTURE.md and package.blood name different packages")
    crossed = collections.defaultdict(list)
    for where, targets in used.items():
        for name in sorted(targets):
            if kind(where_is[name]) not in MAY_USE.get(kind(where), {kind(where_is[name])}):
                crossed[where].append(f"{where} is a {kind(where)} package and uses `{name}`")
    for circle in circles({name_of[where]: targets for where, targets in used.items()}):
        crossed[where_is[circle[0]]].append(f"packages use each other: {', '.join(circle)}")
    return wrong, crossed


def outside(path, code):
    """The lines that reach files, processes or the network from a model or a screen."""
    if kind(package(path)) in ("model", "screens"):
        for m in OUTSIDE.finditer(code):
            yield f"{path}:{code.count(chr(10), 0, m.start()) + 1}: `{m[0]}` belongs to the live part"


def warnings(text):
    """The warnings of blood lint about our packages, as (package, line). Some name a place in a file, and others only the
    test or the function, whose name starts with its package."""
    where_is = {called(file): where for where, file in manifests().items()}
    for line in sorted(set(text.split("\n"))):
        if not COUNTED.search(line):
            continue
        place = re.match(r"([^\s:]+\.blood):\d+:\d+: \w+ lint\[", line)
        # A name can have a dot or a colon of its own later on.
        parts = re.match(r"[\w.]*", line)[0].split(".")
        name = next((n for n in (".".join(parts[:end]) for end in range(len(parts), 0, -1)) if n in where_is), None)
        if place:
            if ours(place[1]):
                yield package(place[1]), line
        elif not name:
            sys.exit(f"style: can't tell which package this warning is about: {line}")
        elif ours(where_is[name] + "/"):
            yield where_is[name], line


def findings(with_reach):
    found, sources, engine = collections.defaultdict(list), {}, {}
    # What the engine and the language name. The tests of the engine have enums that nothing else sees.
    foreign = [frozenset(two) for two in (("Some", "None"), ("Ok", "Err"), ("Less", "Equal", "Greater"))]
    for top in TOPS:
        for file in sorted((ROOT / top).rglob("*.blood")):
            path = file.relative_to(ROOT).as_posix()
            if not ours(path):
                if not path.endswith("_tests.blood"):
                    engine[path] = split(file.read_text())[0]
                    foreign += [cases for _, cases in enums(engine[path])]
                continue
            source = file.read_text()
            code, prose = split(source)
            sources[path] = code
            for n, (line, bare) in enumerate(zip(source.split("\n"), code.split("\n")), 1):
                comment = line.lstrip().startswith("//")
                if len(line) > WIDEST and n not in prose and (comment or len(bare) > WIDEST):
                    found[package(path), "long"].append(f"{path}:{n}: {len(line)} characters")
            if not path.endswith("_tests.blood"):
                if "/samples/" not in path:
                    found[package(path), "dropped"] += dropped(path, source, code)
                    found[package(path), "asks"] += asks(path, source, code)
                found[package(path), "worded"] += worded(path, code)
                found[package(path), "layers"] += outside(path, code)
                if not is_app(package(path)):
                    found[package(path), "fields"] += bare_fields(path, code)
            for name, n, count in parameters(code):
                if count > MOST_PARAMS:
                    found[package(path), "params"].append(f"{path}:{n}: {name} takes {count} parameters")
    shipped = {path: code for path, code in sources.items() if not path.endswith("_tests.blood")}
    known = [one for code in shipped.values() for one in enums(code)]
    for path, code in shipped.items():
        found[package(path), "cases"] += hidden_cases(path, code, known, foreign)
    for path, message in listed_cases(sources):
        found[package(path), "cases"].append(message)
    for where, all_ in bare_items(sources).items():
        found[where, "bare"] += all_
    for where, all_ in of_tests(sources).items():
        found[where, "tests"] += all_
    if with_reach:
        told = reach.promised((ROOT / "docs/SERVICES.md").read_text())
        for where, line in reach.wrong(ROOT, sources, package, is_app, engine, told):
            found[where, "reach"].append(line)
    lint = subprocess.run([ROOT / "b", "lint"], capture_output=True, text=True)
    text = lint.stdout + lint.stderr
    # What the compiler refuses isn't linted.
    if "lint[" not in text and lint.returncode or re.search(r"^\[\w+\] rejected ", text, re.M):
        sys.exit(f"style: blood lint did not run\n{text[-2000:]}")
    for where, line in warnings(text):
        found[where, "lint"].append(line)
    for rule, wrong in zip(("uses", "layers"), uses()):
        for where, all_ in wrong.items():
            found[where, rule] += sorted(set(all_))
    for where, all_ in layout().items():
        found[where, "layout"] += all_
    found["docs", "docs"] += dict.fromkeys(doc_claims.wrong(ROOT))
    for wrong in engine_files.differences(engine_files.upstream()):
        found["pkg/ui", "engine"].append(wrong)
    return found


def main():
    with_reach = "--reach" in sys.argv[1:]
    found = findings(with_reach)
    allowed = json.loads(ALLOWANCE.read_text()) if ALLOWANCE.exists() else None
    now = collections.defaultdict(dict)
    for (where, rule), all_ in sorted(found.items()):
        now[where][rule] = len(all_)
    if "--shrink" in sys.argv[1:]:
        if allowed is not None:
            now = {
                where: {
                    rule: n if rule == "reach" and not with_reach else min(n, now.get(where, {}).get(rule, 0))
                    for rule, n in rules.items()
                }
                for where, rules in allowed.items()
            }
        left = {where: {r: n for r, n in rules.items() if n} for where, rules in now.items()}
        ALLOWANCE.write_text(json.dumps({w: r for w, r in left.items() if r}, indent=2, sort_keys=True) + "\n")
        allowed = json.loads(ALLOWANCE.read_text())
    failed = False
    allowed = allowed or {}
    for (where, rule), all_ in sorted(found.items()):
        limit = allowed.get(where, {}).get(rule, 0)
        if len(all_) > limit:
            failed = True
            print("\n".join(all_))
            print(f"style: {where} has {len(all_)} of `{rule}`, {limit} allowed\n")
    total = sum(len(all_) for all_ in found.values())
    room = sum(n for rules in allowed.values() for rule, n in rules.items() if with_reach or rule != "reach")
    if failed:
        sys.exit(1)
    print(f"ok: style, {total} left of {room} allowed")
    if total < room:
        print("Lower the allowance with ./b style --shrink")


if __name__ == "__main__":
    main()
