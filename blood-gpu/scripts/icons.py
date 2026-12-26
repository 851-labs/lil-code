#!/usr/bin/env python3
"""Turns Pierre's icons into the outlines that pkg/file_icons and pkg/interface_icons embed.

Run it after a change to the lists below: python3 scripts/icons.py FOLDER

FOLDER holds the packages of PACKAGES as npm publishes them. Fetch them into a folder outside of the repository;
without them this says from where. They are only read, in memory: nothing is unpacked, installed or run.
"""
import base64
import hashlib
import io
import json
import math
import re
import sys
import tarfile
import textwrap
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FILES, INTERFACE = ROOT / "pkg/file_icons", ROOT / "pkg/interface_icons"
PACKAGES = {
    "vscode-icons-0.0.14.tgz": (
        "https://registry.npmjs.org/@pierre/vscode-icons/-/vscode-icons-0.0.14.tgz",
        "W8ezrz4wiu6L7XpAIQR59cIvonvtf3tD5GdTLkel//LHWZG+dLkxhGk3MqkgDsyOs7dJ6OZWa+/7qMVWKeUzGQ=="),
    # Only for OLDER.
    "vscode-icons-0.0.12.tgz": (
        "https://registry.npmjs.org/@pierre/vscode-icons/-/vscode-icons-0.0.12.tgz",
        "5kqw5V2EsFwUEYMTeSRwS6k3baUrz8cSawO0JYI6bkJ9RK3hDloG4Cq70e6w7J/XsscBfh0jE8FcGlwiN/jiQg=="),
    "icons-0.9.0.tgz": (
        "https://registry.npmjs.org/@pierre/icons/-/icons-0.9.0.tgz",
        "lsvXfhb0ynOaQ+eFM54h8n3jS39Glh6Mng8VNFnxdwJTh0Mo8OGmU27mA3u8Ayha7bZNsAqhNw3jaflnPQEH/Q=="),
}

# Drawings that are taken from the older version. 0.0.13 drew the whale of Docker anew, without its containers.
OLDER = ["docker"]

# What Pierre's set lacks. The drop and the M are ours, in its style and its colors; the lock is from its other set.
RED, CYAN, GRAY = ("#d52c36", "#ff6762"), ("#1ca1c7", "#68cdf2"), ("#84848A", "#adadb1")
SQUIRCLE = "M8 1C2.24 1 1 2.24 1 8s1.24 7 7 7 7-1.24 7-7-1.24-7-7-7"
OWN = {
    "blood": (RED, [(
        "M7.6 1.2a.5.5 0 0 1 .8 0C9.6 2.7 13 7 13 10a5 5 0 0 1-10 0C3 7 6.4 2.7 7.6 1.2Z"
        "M5 10a.5.5 0 0 1 1 0A2 2 0 0 0 8 12a.5.5 0 0 1 0 1A3 3 0 0 1 5 10Z", 100, True)]),
    "metal": (CYAN, [(SQUIRCLE, 20, False), ("M4 11.5V4.5H5.6L8 8.4 10.4 4.5H12V11.5H10.5V7L8.5 10.2H7.5L5.5 7V11.5Z", 100, False)]),
}
# Names and endings that come before Pierre's own.
OWN_NAMES = {
    "file-text-duo": "license licence copying notice authors contributors changelog license.txt license.md license-mit "
    "license-apache",
    "lock": "go.sum package.resolved",
    "bash-duo": "b configure gradlew mvnw makefile justfile pre-commit pre-push commit-msg .profile .envrc .bash_logout "
    ".bash_aliases .zlogin",
    "git": ".git-blame-ignore-revs .gitconfig",
}
OWN_ENDINGS = {
    "blood": "blood", "metal": "metal metal.inc metallib", "lock": "lock",
    "file-text-duo": "toml plist xml entitlements xcconfig strings pdf properties", "image-duo": "heic heif",
    "lang-c": "inc", "file-zip-duo": "dmg zst",
}

# The kit's symbols by the name that kit.Symbol gives them, and the icon that stands in for each: turned by that many
# degrees to the right, or in a mirror. What isn't here keeps its SF Symbol.
STAND_INS = """
archivebox=Bin arrow.clockwise=Reload arrow.counterclockwise=Reload/mirror arrow.down=ArrowRight/90
arrow.down.to.line=Download arrow.triangle.branch=Branch arrow.turn.down.left=Replace arrow.up=ArrowRight/270
arrow.up.right=ArrowUpRight arrow.up.right.square=Share arrow.uturn.backward=Reply bold=TextBold bolt.circle=Bolt
book=Book bubble.left=Comment bubble.middle.bottom=Comment calendar=Calendar chart.xyaxis.line=LineGraphAxis
checkmark=Check checkmark.circle.fill=LinearDone checkmark.shield=ShieldKeyhole chevron.backward=ChevronSm/90
chevron.down=ChevronSm chevron.forward=ChevronSm/270 chevron.left.forwardslash.chevron.right=Code
chevron.right=ChevronSm/270 chevron.up.chevron.down=Chevrons circle.fill=CircleFill circle.lefthalf.filled=ColorAuto
clock=Waiting command=Terminal cpu=Token desktopcomputer=Desktop display=Desktop doc=File doc.on.doc=Copy
doc.text=FileText ellipsis=Ellipsis exclamationmark.bubble=CommentIssue exclamationmark.circle=Issue
exclamationmark.triangle=CiWarning exclamationmark.triangle.fill=CiWarningFill eye=Eye eye.slash=EyeSlash folder=Folder
folder.badge.plus=FolderPlus gearshape=Gear info.circle=Info info.circle.fill=InfoFill italic=TextItalics key=Key
laptopcomputer=Laptop link=Link list.bullet=ListUnordered lock=Lock lock.open=LockOpen magnifyingglass=Search
minus=Minus minus.circle=Archived note.text=FileRichText paintpalette=Themes paperclip=Paperclip pencil=Pencil
person.bubble=Convo person.fill=Person photo=Image pin=Pin plus=Plus plus.forwardslash.minus=SymbolDiffstat
puzzlepiece=Extensions questionmark.bubble=Question scroll=Logs server.rack=Server sidebar.left=SidebarLeft
sidebar.right=Sidebar slider.horizontal.3=Switches sparkles=Sparkles square.and.arrow.up=Share
square.and.pencil=PencilSquircle square.on.square=Copy square.stack.3d.up=Layers strikethrough=TextStrike
switch.2=Switches tag=Tag terminal=Terminal text.alignleft=Paragraph text.bubble=Comment text.bubble.fill=CommentFill
textformat=Type trash=Trash tray=Inbox wrench=Wrench xmark=X xmark.circle.fill=CiFailedFill
"""


def package(folder: Path, name: str) -> dict[str, str]:
    """The text files of a package by their path in it."""
    url, wanted = PACKAGES[name]
    path = folder / name
    if not path.is_file():
        sys.exit(f"icons: {path} is missing. It comes from {url}")
    data = path.read_bytes()
    if base64.b64encode(hashlib.sha512(data).digest()).decode() != wanted:
        sys.exit(f"icons: {path} isn't the pinned version")
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        return {m.name.removeprefix("package/"): tar.extractfile(m).read().decode()
                for m in tar if m.isfile() and m.name.endswith((".svg", ".json"))}


def arc(x0, y0, rx, ry, turn, large, sweep, x, y):
    """An elliptical arc as cubic curves, as appendix B.2.4 of SVG 2 describes it."""
    if (x0, y0) == (x, y):
        return []
    if not rx or not ry:
        return [("L", [x, y])]
    rx, ry, phi = abs(rx), abs(ry), math.radians(turn)
    cos, sin = math.cos(phi), math.sin(phi)
    dx, dy = (x0 - x) / 2, (y0 - y) / 2
    a, b = cos * dx + sin * dy, cos * dy - sin * dx
    grow = math.sqrt((a / rx) ** 2 + (b / ry) ** 2)
    if grow > 1:
        rx, ry = rx * grow, ry * grow
    under = (rx * b) ** 2 + (ry * a) ** 2
    f = math.sqrt(max(0.0, ((rx * ry) ** 2 - under) / under)) * (-1 if large == sweep else 1)
    cx, cy = f * rx * b / ry, -f * ry * a / rx
    start = math.atan2((b - cy) / ry, (a - cx) / rx)
    span = math.atan2((-b - cy) / ry, (-a - cx) / rx) - start
    if sweep and span < 0:
        span += math.tau
    if not sweep and span > 0:
        span -= math.tau
    mx, my = cos * cx - sin * cy + (x0 + x) / 2, sin * cx + cos * cy + (y0 + y) / 2
    n = max(1, math.ceil(abs(span) / (math.pi / 2) - 1e-9))
    step = span / n
    k = 4 / 3 * math.tan(step / 4)

    def at(px, py):
        return [mx + cos * rx * px - sin * ry * py, my + sin * rx * px + cos * ry * py]

    out = []
    for i in range(n):
        p, q = start + i * step, start + (i + 1) * step
        out.append(("C", at(math.cos(p) - k * math.sin(p), math.sin(p) + k * math.cos(p))
                    + at(math.cos(q) + k * math.sin(q), math.sin(q) - k * math.cos(q)) + at(math.cos(q), math.sin(q))))
    out[-1][1][4:] = [x, y]
    return out


class Reader:
    """Numbers and flags of a path, which may stand without anything between them."""
    def __init__(self, text: str):
        self.text, self.at = text, 0

    def skip(self):
        while self.at < len(self.text) and self.text[self.at] in " ,\n\t":
            self.at += 1

    def command(self):
        self.skip()
        if self.at < len(self.text) and self.text[self.at].isalpha():
            self.at += 1
            return self.text[self.at - 1]
        return None

    def number(self) -> float:
        self.skip()
        m = re.compile(r"[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?").match(self.text, self.at)
        self.at = m.end()
        return float(m[0])

    def flag(self) -> bool:
        self.skip()
        self.at += 1
        assert self.text[self.at - 1] in "01"
        return self.text[self.at - 1] == "1"


def path(d: str) -> list[tuple[str, list[float]]]:
    """The path with nothing but M, L, C and Z in whole coordinates."""
    r, out = Reader(d), []
    x = y = sx = sy = 0.0
    bend = None  # the last control point, and whether it was of a cubic curve
    now = None
    while True:
        r.skip()
        if r.at >= len(r.text):
            return out
        new = r.command()
        now = new or {"M": "L", "m": "l"}.get(now, now)
        ox, oy = (x, y) if now.islower() else (0.0, 0.0)
        kind, was, bend = now.upper(), bend, None
        if kind == "Z":
            out.append(("Z", []))
            x, y = sx, sy
        elif kind in "ML":
            x, y = ox + r.number(), oy + r.number()
            out.append((kind, [x, y]))
            if kind == "M":
                sx, sy = x, y
        elif kind in "HV":
            if kind == "H":
                x = ox + r.number()
            else:
                y = oy + r.number()
            out.append(("L", [x, y]))
        elif kind in "CS":
            if kind == "C":
                a, b = ox + r.number(), oy + r.number()
            else:
                a, b = (2 * x - was[0], 2 * y - was[1]) if was and was[2] else (x, y)
            c, e = ox + r.number(), oy + r.number()
            x, y = ox + r.number(), oy + r.number()
            out.append(("C", [a, b, c, e, x, y]))
            bend = (c, e, True)
        elif kind in "QT":
            if kind == "Q":
                a, b = ox + r.number(), oy + r.number()
            else:
                a, b = (2 * x - was[0], 2 * y - was[1]) if was and not was[2] else (x, y)
            p, q = ox + r.number(), oy + r.number()
            out.append(("C", [x + (a - x) * 2 / 3, y + (b - y) * 2 / 3, p + (a - p) * 2 / 3, q + (b - q) * 2 / 3, p, q]))
            x, y = p, q
            bend = (a, b, False)
        else:
            assert kind == "A", kind
            rx, ry, turn, large, sweep = r.number(), r.number(), r.number(), r.flag(), r.flag()
            p, q = ox + r.number(), oy + r.number()
            out += arc(x, y, rx, ry, turn, large, sweep, p, q)
            x, y = p, q


# In how many steps a gradient fades, each a layer. More can't be told apart at the size of an icon.
FADE_STEPS = 16


def faded(shape, gradient) -> list[tuple[list[tuple[str, list[float]]], int]]:
    """The layers, each with how much it covers in percent, that make up a shape with a gradient. An outline has none.

    Each layer reaches from the start of the fade to one step less far than the one before. They lie over one another
    instead of side by side, which would show a seam at every step.
    """
    x1, y1, x2, y2 = (float(gradient.get(k)) for k in ("x1", "y1", "x2", "y2"))
    stops = [(float(s.get("offset", 0)), s.get("stop-color"), float(s.get("stop-opacity", 1))) for s in gradient]
    assert [s[::2] for s in stops] == [(0, 1), (1, 0)] and stops[0][1] == stops[1][1], stops
    assert gradient.get("gradientUnits") == "userSpaceOnUse"
    along = (x2 - x1) ** 2 + (y2 - y1) ** 2
    corners = []
    for command, p in shape:
        if command == "C":
            x, y = corners[-1]
            for i in range(1, 9):
                t, u = i / 8, 1 - i / 8
                corners.append(tuple(u ** 3 * a + 3 * u * u * t * b + 3 * u * t * t * c + t ** 3 * d
                                     for a, b, c, d in ((x, p[0], p[2], p[4]), (y, p[1], p[3], p[5]))))
        elif command != "Z":
            assert command == "L" or not corners, "one closed path"
            corners.append(tuple(p))

    def far(p) -> float:
        return ((p[0] - x1) * (x2 - x1) + (p[1] - y1) * (y2 - y1)) / along

    out, shows = [], 1.0
    for step in range(FADE_STEPS, 0, -1):
        end, cut = step / FADE_STEPS, []
        for p, q in zip(corners, corners[1:] + corners[:1]):
            a, b = far(p) - end, far(q) - end
            if a <= 0:
                cut.append(p)
            if a * b < 0:
                cut.append((p[0] + (q[0] - p[0]) * a / (a - b), p[1] + (q[1] - p[1]) * a / (a - b)))
        # What is still missing in the middle of this step, after the layers that reach farther.
        cover = round((1 - (end - 0.5 / FADE_STEPS) / shows) * 100)
        shows *= 1 - cover / 100
        out.append(([("M" if i == 0 else "L", list(p)) for i, p in enumerate(cut)] + [("Z", [])], cover))
    return out


def layers(svg: str):
    """The box of an icon, and of each layer: its path, how much it covers, its fill rule, its color and its class."""
    root = ET.fromstring(svg)
    left, top, w, h = map(float, root.get("viewBox").split())
    assert (left, top) == (0, 0)
    out = []

    def walk(node, cover):
        tag = node.tag.split("}")[-1]
        if tag in ("defs", "style", "clipPath"):
            return
        assert tag in ("svg", "g", "path", "circle") and not node.get("transform") and not node.get("stroke"), tag
        cover *= float(node.get("opacity", 1))
        if tag == "circle":
            x, y, r = (float(node.get(k)) for k in ("cx", "cy", "r"))
            d = f"M{x - r} {y}A{r} {r} 0 0 1 {x + r} {y}A{r} {r} 0 0 1 {x - r} {y}Z"
        else:
            d = node.get("d")
        if tag in ("path", "circle"):
            fill = node.get("fill")
            if fill.startswith("url("):
                assert cover == 1
                gradient = next(n for n in root.iter() if n.get("id") == fill[5:-1])
                out.extend([shape, part, False, None, None] for shape, part in faded(path(d), gradient))
            else:
                out.append([path(d), round(cover * 100), node.get("fill-rule") == "evenodd", fill, node.get("class")])
        for child in node:
            walk(child, cover)

    walk(root, 1.0)
    return (w, h), out


def turned(shape, how: str, w: float, h: float):
    def put(x, y):
        x, y = x - w / 2, y - h / 2
        x, y = {"mirror": (-x, y), "90": (-y, x), "270": (y, -x), "": (x, y)}[how]
        return x + w / 2, y + h / 2
    return [(c, [n for i in range(0, len(p), 2) for n in put(p[i], p[i + 1])]) for c, p in shape]


def number(value: float) -> str:
    return f"{value:.3f}".rstrip("0").rstrip(".").replace("-0.", "-.").removeprefix("0") or "0"


def outline(name: str, box, parts) -> str:
    """One entry of a C table."""
    commands = "|".join("".join(c for c, _ in shape) for shape, *_ in parts)
    points = ",".join(number(n).replace("-0", "0") if number(n) == "-0" else number(n)
                      for shape, *_ in parts for _, p in shape for n in p)
    covers = ",".join(f"{cover} | UI_OUTLINE_EVEN_ODD" if holes else f"{cover}" for _, cover, holes, *_ in parts)
    return (f'    {{ "{name}", {{ 0, 0, {number(box[0])}, {number(box[1])} }}, 0, false, "{commands}",\n'
            f"      (const float[]){{ {points} }}, NULL, (const uint8_t[]){{ {covers} }} }},\n")


def table(head: str, entries: list[str], tail: str) -> str:
    return (head + '#include "../ui/mac/ui_outlines.h"\n\nstatic const UiOutline shapes[] = {\n' + "".join(entries)
            + "};\n\n" + tail)


def camel(slug: str) -> str:
    return "".join(part.capitalize() for part in slug.split("-"))


def slug(icon: str) -> str:
    return re.sub(r"^lang-|-duo$|-2$", "", re.sub(r"-duo$", "", icon))


def wrapped(words: list[str], lead: str, gap: str) -> str:
    return "\n".join(textwrap.wrap(gap.join(words), 118, initial_indent=lead, subsequent_indent=lead,
                                   break_long_words=False, break_on_hyphens=False))


def shades(light: str, dark: str) -> str:
    return f"kit.Shades {{ light: 0x{light[1:].lower()}, dark: 0x{dark[1:].lower()} }}"


def files(pierre: dict[str, str], other: dict[str, str]) -> None:
    theme = json.loads(pierre["icons/theme-complete.json"])
    # The two that Pierre doesn't list by a file: those of folders come with it.
    icons = [i for i in theme["iconDefinitions"] if not i.endswith("_light")]
    entries, facts = [], {}
    for icon in icons:
        dark, light = (pierre["icons/" + theme["iconDefinitions"][i]["iconPath"][2:]] for i in (icon, icon + "_light"))
        box, parts = layers(dark)
        _, pale = layers(light)
        name = slug(icon)
        entries.append(outline(f"file.{name}", box, parts))
        ink = [next(p[3] for p in reversed(one) if p[3]) for one in (pale, parts)]
        under = [re.search(r"\.bg\{fill:(#\w+)\}", svg) for svg in (light, dark)]
        if under[0]:
            back, front = ([p for p in parts if (p[4] == "bg") == b] for b in (True, False))
            assert parts == back + front, icon
            entries += [outline(f"file.{name}.back", box, back), outline(f"file.{name}.front", box, front)]
        facts[icon] = (name, ink, [m[1] for m in under] if under[0] else None)
    for icon, (ink, parts) in OWN.items():
        entries.append(outline(f"file.{icon}", (16, 16), [[path(d), cover, holes] for d, cover, holes in parts]))
        facts[icon] = (icon, ink, None)
    box, parts = layers(other["svg/IconLock.svg"])
    entries.append(outline("file.lock", box, parts))
    facts["lock"] = ("lock", GRAY, None)

    names, endings = {}, {}
    for icon, words in OWN_NAMES.items():
        names |= {w: icon for w in words.split()}
    for icon, words in OWN_ENDINGS.items():
        endings |= {w: icon for w in words.split()}
    # No file of ours differs from another only by its capitals.
    for mine, theirs in ((names, theme["fileNames"]), (endings, theme["fileExtensions"])):
        for word, icon in theirs.items():
            mine.setdefault(word.lower(), icon)
    lookups = []
    for title, what, words in (("by_name", "a whole name", names), ("by_ending", "what follows a dot", endings)):
        by_icon: dict[str, list[str]] = {}
        for word, icon in words.items():
            by_icon.setdefault(icon, []).append(f'"{word}"')
        rows = []
        for icon, found in by_icon.items():
            lines, end = ["        " + found[0]], f" => .Some(.{camel(facts[icon][0])})\n"
            for word in found[1:]:
                if len(lines[-1]) + len(word) + len(end) > 116:
                    # A line of a pattern starts with its bar.
                    lines.append("       ")
                lines[-1] += " | " + word
            rows.append("\n".join(lines) + end)
        lookups.append(f"/// The icon for {what}, in lowercase.\nfn {title}(low: str) -> Option<Icon> {{\n    match low {{\n"
                       + "".join(rows) + "        _ => .None\n    }\n}\n")
    cases = wrapped([camel(f[0]) for f in facts.values()], "    ", ", ")
    rows = "".join(
        f'        .{camel(name)} => Facts {{'
        + (f'\n            name: "{name}", ink: {shades(*ink)}\n            under: .Some({shades(*under)})\n        }}\n'
           if under else f' name: "{name}", ink: {shades(*ink)} }}\n')
        for name, ink, under in facts.values())
    (FILES / "shapes.c").write_text(table(
        "// Icons for files and folders, as symbols that the engine draws. Made by scripts/icons.py from Pierre's\n"
        "// vscode-icons 0.0.14, Docker's from 0.0.12, with three more. Don't edit it. THIRD_PARTY_NOTICES.md has the license.\n", entries,
        "__attribute__((constructor)) static void add_shapes(void) "
        "{ ui_add_outlines(shapes, sizeof shapes / sizeof shapes[0]); }\n"))
    (FILES / "catalog.blood").write_text(
        "/// Made by scripts/icons.py from Pierre's vscode-icons 0.0.14. Don't edit it.\nnamespace file_icons\n\n"
        f"@derive(Copy, Eq, Show, std.Variants)\npub enum Icon {{\n{cases}\n}}\n\n"
        "/// What an icon is called, its color, and that of its other layer if it has two.\n"
        "struct Facts { name: str, ink: kit.Shades, under: Option<kit.Shades> = .None }\n"
        f"fn Icon.facts(i: Icon) -> Facts {{\n    match i {{\n{rows}    }}\n}}\n\n" + "\n".join(lookups))
    print(f"{len(facts)} file icons, {(FILES / 'shapes.c').stat().st_size // 1024} KB")


def interface(pierre: dict[str, str]) -> None:
    entries, names = [], []
    for pair in STAND_INS.split():
        symbol, icon = pair.split("=")
        icon, _, how = icon.partition("/")
        (w, h), parts = layers(pierre[f"svg/Icon{icon}.svg"])
        entries.append(outline(symbol, (w, h), [[turned(p[0], how, w, h), *p[1:]] for p in parts]))
        names.append(f'"{symbol}"')
    (INTERFACE / "shapes.c").write_text(table(
        "// Stand-ins for SF Symbols, by the same names. Made by scripts/icons.py from Pierre's icons 0.9.0. Don't edit\n"
        "// it. THIRD_PARTY_NOTICES.md has the license.\n", entries,
        "void interface_icons_add(void) {\n    static bool there;\n"
        "    if (!there) ui_add_outlines(shapes, sizeof shapes / sizeof shapes[0]);\n    there = true;\n}\n"))
    (INTERFACE / "names.blood").write_text(
        "/// Made by scripts/icons.py from Pierre's icons 0.9.0. Don't edit it.\nnamespace interface_icons\n\n"
        f"/// The symbols of the kit that have a stand-in.\npub const NAMES: [str; {len(names)}] = [\n"
        + wrapped(names, "    ", ", ") + "\n]\n")
    print(f"{len(names)} interface icons, {(INTERFACE / 'shapes.c').stat().st_size // 1024} KB")


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    folder = Path(sys.argv[1])
    ours, older, other = (package(folder, name) for name in PACKAGES)
    for icon in OLDER:
        for look in ("", "-light", "-color", "-color-light"):
            path = f"icons/{icon}{look}.svg"
            assert path in ours
            ours[path] = older[path]
    files(ours, other)
    interface(other)


main()
