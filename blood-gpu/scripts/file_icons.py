"""Turns Material Icon Theme's icons into the outlines and lists of names of pkg/file_icons. icons.py runs it."""
import json
import math
import re
import xml.etree.ElementTree as ET
from pathlib import Path

from outlines import Fade, camel, outline, path, table, wrapped

FILES = Path(__file__).resolve().parents[1] / "pkg/file_icons"

# The icons that OpenCode and Rune Kit chose out of about 1100. Every folder comes open and closed.
CHOSEN = """
angular appveyor astro-config audio authors babel browserlist bun c capacitor certificate changelog circleci clojure
cmake conduct console contributing cpp credits csharp css cypress dart database deno dependabot docker document
editorconfig elixir elm erlang eslint favicon firebase fsharp gatsby gemfile git gitpod gleam go go-mod gradle grain
graphql grunt gulp h haskell hjson hpp html image installation ionic java javascript javascript-map jest jsconfig json
julia key kotlin kubernetes lerna less lock log lua makefile markdown maven mdx netlify next nim nodejs nuxt nx
objective-c objective-cpp ocaml odin pdf perl php playwright pnpm poetry powerpoint powershell prettier prisma proto
puppeteer python r react react_ts readme remix renovate robots rocket rollup ruby rust sass scala settings storybook
stylus supabase svelte svg swift tailwindcss terraform test-js test-jsx test-ts tex toml travis tsconfig tune
turborepo typescript typescript-def vercel video visualstudio vite vitest vlang vscode webassembly webpack word
wrangler xml yaml yarn zig zip
"""
FOLDERS = """
android api aws azure-pipelines backup buildkite ci circleci components config container content controller css cursor
cypress database desktop dist docker docs drizzle environment examples firebase flutter font functions gh-workflows
git github gitlab helper hook i18n images intellij interface ios job keys kubernetes layout less lib linux log macos
middleware mobile mock netlify ngrx-store node packages prisma public queue redux-reducer routes sass scripts secure
seeders serverless src store storybook supabase target tasks temp template terraform test tools typescript utils
vercel views vscode windows
"""
# The theme leaves these to the language that VS Code finds for a file. Which endings and names its languages have.
LANGUAGES = {
    "typescript": "ts mts cts", "javascript": "js mjs cjs es6", "html": "html htm xhtml shtml", "yaml": "yaml yml",
    "php": "php phtml php4 php5", "objective-c": "m", "objective-cpp": "mm", "perl": "pl pm pod psgi",
    "python": "pyw pyi pyt cpy", "cpp": "cc cxx c++ hh hxx h++ ipp inl", "ruby": "rbw rake gemspec podspec",
    "shellscript": "bash zsh ksh csh fish bashrc zshrc profile zprofile zshenv zlogin bash_profile bash_aliases "
    "bash_logout ebuild", "json": "webmanifest geojson har code-workspace", "bat": "bat cmd", "tex": "tex ltx sty cls",
    "scss": "scss", "sql": "sql dsql", "vb": "vb bas vbs", "fsharp": "fs fsi fsx", "xml": "xsd xsl xslt plist csproj",
    "markdown": "mkd mdown markdn", "properties": "conf properties cfg", "ini": "ini", "clojure": "edn", "grain": "gr",
    "dockerfile": "containerfile", "erlang": "erl hrl", "elixir": "ex exs eex heex", "julia": "jl", "nim": "nim nims",
    "makefile": "mk mak", "graphql": "graphql gql", "haskell": "hs lhs", "groovy": "gradle",
}
LANGUAGE_NAMES = {
    "makefile": "makefile gnumakefile ocamlmakefile", "dockerfile": "containerfile",
    "ruby": "rakefile podfile brewfile fastfile appfile", "shellscript": "pkgbuild apkbuild", "json": "composer.lock",
}
# Everything is drawn on this grid, whatever grid the original has.
GRID = 32


class Matrix(tuple):
    """a b c d e f, as SVG has them."""
    def __matmul__(self, o: "Matrix") -> "Matrix":
        a, b, c, d, e, f = self
        return Matrix((a * o[0] + c * o[1], b * o[0] + d * o[1], a * o[2] + c * o[3], b * o[2] + d * o[3],
                       a * o[4] + c * o[5] + e, b * o[4] + d * o[5] + f))

    def put(self, x: float, y: float) -> tuple[float, float]:
        a, b, c, d, e, f = self
        return a * x + c * y + e, b * x + d * y + f


SAME = Matrix((1, 0, 0, 1, 0, 0))


def matrix(text) -> Matrix:
    out = SAME
    for what, inner in re.findall(r"(\w+)\(([^)]*)\)", text or ""):
        n = [float(v) for v in re.findall(r"[-+]?[\d.]+(?:e[-+]?\d+)?", inner)]
        if what == "matrix":
            out @= Matrix(n)
        elif what == "translate":
            out @= Matrix((1, 0, 0, 1, n[0], n[1] if len(n) > 1 else 0))
        elif what == "scale":
            out @= Matrix((n[0], 0, 0, n[-1], 0, 0))
        else:
            assert what == "rotate" and len(n) == 1, what
            cos, sin = math.cos(math.radians(n[0])), math.sin(math.radians(n[0]))
            out @= Matrix((cos, sin, -sin, cos, 0, 0))
    return out


def ellipse(x: float, y: float, rx: float, ry: float) -> str:
    return f"M{x - rx} {y}A{rx} {ry} 0 0 1 {x + rx} {y}A{rx} {ry} 0 0 1 {x - rx} {y}Z"


def drawing(node) -> str:
    """What a shape draws, as a path."""
    def of(key: str) -> float:
        return float(node.get(key, 0))

    tag = node.tag.split("}")[-1]
    if tag == "circle":
        return ellipse(of("cx"), of("cy"), of("r"), of("r"))
    if tag == "ellipse":
        return ellipse(of("cx"), of("cy"), of("rx"), of("ry"))
    if tag == "rect":
        x, y, w, h, r = (of(k) for k in ("x", "y", "width", "height", "rx"))
        if not r:
            return f"M{x} {y}h{w}v{h}h{-w}Z"
        turn = f"a{r} {r} 0 0 1 "
        return (f"M{x + r} {y}h{w - 2 * r}{turn}{r} {r}v{h - 2 * r}{turn}{-r} {r}h{2 * r - w}{turn}{-r} {-r}"
                f"v{2 * r - h}{turn}{r} {-r}Z")
    assert tag == "path", tag
    return node.get("d")


def ink(text: str) -> int:
    assert re.fullmatch(r"#([\da-fA-F]{3}|[\da-fA-F]{6})", text), text
    return int(text[1:] if len(text) == 7 else "".join(c * 2 for c in text[1:]), 16)


def placed(shape, to: Matrix):
    return [(c, [n for i in range(0, len(p), 2) for n in to.put(p[i], p[i + 1])]) for c, p in shape]


def bent(at, p, steps: int):
    """Points along a curve, without the one it starts at."""
    return [tuple(u ** 3 * a + 3 * u * u * t * b + 3 * u * t * t * c + t ** 3 * d
                  for a, b, c, d in ((at[0], *p[0::2]), (at[1], *p[1::2])))
            for t, u in ((i / steps, 1 - i / steps) for i in range(1, steps + 1))]


def reached(shape):
    """Points that a shape goes through, close enough together for its box."""
    out = []
    for c, p in shape:
        out += bent(out[-1], p, 16) if c == "C" else [tuple(p)] if p else []
    return out


def faded(node, shape, to: Matrix) -> Fade:
    x1, y1, x2, y2 = (float(node.get(k, default)) for k, default in (("x1", 0), ("y1", 0), ("x2", 1), ("y2", 0)))
    if node.get("gradientUnits") != "userSpaceOnUse":
        xs, ys = zip(*reached(shape))
        to @= Matrix((max(xs) - min(xs), 0, 0, max(ys) - min(ys), min(xs), min(ys)))
    to @= matrix(node.get("gradientTransform"))
    a, b, c, d, *_ = to
    # How fast the gradient goes on across and down the grid. Its lines of one color stay straight through every
    # matrix, but no longer at a right angle to the line from start to end, so the end is a new one.
    along, area = (x2 - x1) ** 2 + (y2 - y1) ** 2, a * d - b * c
    gx, gy = (x2 - x1) / along, (y2 - y1) / along
    gx, gy = (gx * d - gy * b) / area, (gy * a - gx * c) / area
    start, steep = to.put(x1, y1), gx * gx + gy * gy
    stops = []
    for s in node:
        assert float(s.get("stop-opacity", 1)) == 1
        at = s.get("offset", "0")
        stops.append((float(at[:-1]) / 100 if at.endswith("%") else float(at), ink(s.get("stop-color"))))
    assert 2 <= len(stops) <= 8
    return Fade(start, (start[0] + gx / steep, start[1] + gy / steep), stops)


def stroked(shape, half: float):
    """The band along a path. Each piece goes around the same way, so where they lie over one another stays full."""
    out = []

    def band(p, q):
        far = math.dist(p, q)
        if far:
            x, y = (q[1] - p[1]) / far * half, (p[0] - q[0]) / far * half
            corners = (p[0] + x, p[1] + y), (q[0] + x, q[1] + y), (q[0] - x, q[1] - y), (p[0] - x, p[1] - y)
            for i, corner in enumerate(corners):
                out.append(("L" if i else "M", list(corner)))
            out.append(("Z", []))

    at = start = (0.0, 0.0)
    for c, p in shape:
        if c == "M":
            at = start = tuple(p)
        elif c == "C":
            for to in bent(at, p, 10):
                band(at, to)
                at = to
        else:
            to = start if c == "Z" else tuple(p)
            band(at, to)
            at = to
    return out


def layers(svg: str):
    """Of each layer: its path, how much it covers in percent, whether its holes are even-odd, and its color or Fade."""
    root = ET.fromstring(svg)
    left, top, w, h = map(float, root.get("viewBox").split())
    known = {n.get("id"): n for n in root.iter() if n.get("id")}
    scale = GRID / max(w, h)
    whole = Matrix((scale, 0, 0, scale, GRID / 2 - (left + w / 2) * scale, GRID / 2 - (top + h / 2) * scale))
    out = []

    def walk(node, to: Matrix, cover: float, fill: str, rule: str):
        tag = node.tag.split("}")[-1]
        if tag in ("defs", "linearGradient", "title"):
            return
        # A group that is let through as a whole isn't the same as each of its shapes.
        assert tag in ("svg", "g", "use") or not len(node), tag
        assert tag not in ("svg", "g", "use") or not node.get("opacity"), tag
        to @= matrix(node.get("transform"))
        fill, rule = node.get("fill", fill), node.get("fill-rule", rule)
        cover *= float(node.get("opacity", 1))
        if tag == "use":
            href = node.get("href") or node.get("{http://www.w3.org/1999/xlink}href")
            to @= Matrix((1, 0, 0, 1, float(node.get("x", 0)), float(node.get("y", 0))))
            walk(known[href[1:]], to, cover, fill, rule)
        elif tag not in ("svg", "g"):
            shape = path(drawing(node))
            part = round(cover * float(node.get("fill-opacity", 1)) * 100)
            if fill != "none" and part:
                paint = faded(known[fill[5:-1]], shape, to) if fill.startswith("url(") else ink(fill)
                assert part == 100 or isinstance(paint, int)
                out.append([placed(shape, to), part, rule == "evenodd", paint])
            if node.get("stroke", "none") != "none":
                half = float(node.get("stroke-width", 1)) / 2
                out.append([placed(stroked(shape, half), to), round(cover * 100), False, ink(node.get("stroke"))])
        for child in node if tag != "use" else ():
            walk(child, to, cover, fill, rule)

    walk(root, whole, 1.0, "#000", "nonzero")
    # `outline` has a layer's color in fifth place.
    return [[shape, cover, holes, None, paint] for shape, cover, holes, paint in out]


def lookup(title: str, about: str, words: dict[str, str]) -> str:
    rows = [f'Named {{ word: "{word}", icon: .{camel(icon)} }}'
            for word, icon in sorted(words.items(), key=lambda w: w[0].encode())]
    # An entry stays on one line.
    lines = wrapped([r.replace(" ", "\0") for r in rows], "    ", ", ").replace("\0", " ")
    return f"/// {about}\nconst {title}: [Named; {len(rows)}] = [\n" + lines + "\n]\n"


def write(theme: dict[str, str]) -> None:
    icons = CHOSEN.split() + ["folder"] + ["folder-" + f for f in FOLDERS.split()]
    entries, rows = [], []
    for icon in icons:
        pale = f"icons/{icon}_light.svg" in theme
        for look in ("", "-open") if icon.startswith("folder") else ("",):
            assert pale == (f"icons/{icon}{look}_light.svg" in theme), icon
            for shade in ("", "_light") if pale else ("",):
                name = f"file.{icon}{look}".replace("_", "-") + shade.replace("_", ".")
                entries.append(outline(name, (GRID, GRID), layers(theme[f"icons/{icon}{look}{shade}.svg"])))
        called = icon.replace("_", "-")
        rows.append(f'        .{camel(icon)} => Facts {{ name: "{called}"' + (", pale: true" if pale else "") + " }\n")

    rules = json.loads(theme["dist/material-icons.json"])
    of = {"fileNames": {}, "fileExtensions": {}, "folderNames": {}}
    for kind, words in of.items():
        # VS Code looks a name up in lowercase. One with the folder it is in isn't looked up here.
        words.update({w.lower(): i for w, i in rules[kind].items() if i in icons and "/" not in w})
    for table_of, kind in ((LANGUAGES, "fileExtensions"), (LANGUAGE_NAMES, "fileNames")):
        for language, words in table_of.items():
            if (icon := rules["languageIds"].get(language)) in icons:
                of[kind] = {**{w: icon for w in words.split()}, **of[kind]}
    # A folder is listed as NAME, .NAME, _NAME and __NAME__. `folder_icon` takes that off again.
    bare = {bare_name(w): i for w, i in of["folderNames"].items()}
    assert all(of["folderNames"].get(f, i) == i for w, i in bare.items() for f in (w, "." + w, "_" + w, f"__{w}__"))
    (FILES / "shapes.c").write_text(table(
        "// Icons for files and folders in many colors, as symbols that the engine draws. Made by scripts/icons.py from\n"
        "// Material Icon Theme 5.27.0. Don't edit it. THIRD_PARTY_NOTICES.md has the license.\n", entries,
        "__attribute__((constructor)) static void add_shapes(void) "
        "{ ui_add_outlines(shapes, sizeof shapes / sizeof shapes[0]); }\n"))
    cases = wrapped([camel(i) for i in icons], "    ", ", ")
    (FILES / "catalog.blood").write_text(
        "/// Made by scripts/icons.py from Material Icon Theme 5.27.0. Don't edit it.\nnamespace file_icons\n\n"
        f"@derive(Copy, Eq, Show, std.Variants)\npub enum Icon {{\n{cases}\n}}\n\n"
        "/// What an icon is called, and whether it has other colors for a light background.\n"
        "struct Facts { name: str, pale: bool = false }\n"
        f"fn Icon.facts(i: Icon) -> Facts {{\n    match i {{\n{''.join(rows)}    }}\n}}\n\n"
        "/// A name in lowercase and its icon. The lists are in the order of the bytes of the names.\n"
        "struct Named { word: str, icon: Icon }\n"
        + lookup("NAMES", "Whole names of files.", of["fileNames"])
        + lookup("ENDINGS", "What follows a dot in the name of a file.", of["fileExtensions"])
        + lookup("FOLDERS", "Names of folders, without what `folder_icon` takes off.", bare))
    print(f"{len(entries)} file icons, {(FILES / 'shapes.c').stat().st_size // 1024} KB, "
          f"{len(of['fileNames'])} names, {len(of['fileExtensions'])} endings, {len(bare)} folders")


def bare_name(folder: str) -> str:
    if len(folder) > 4 and folder.startswith("__") and folder.endswith("__"):
        return folder[2:-2]
    return folder[1:] if folder[0] in "._" else folder
