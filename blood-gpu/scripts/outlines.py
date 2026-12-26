"""What the scripts that make icons share: reading the pinned packages and SVG paths, and writing tables of outlines."""
import base64
import hashlib
import io
import math
import re
import sys
import tarfile
import textwrap
from dataclasses import dataclass
from pathlib import Path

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
    "material-icon-theme-5.27.0.tgz": (
        "https://registry.npmjs.org/material-icon-theme/-/material-icon-theme-5.27.0.tgz",
        "zB3LtPY2n6z4Kp5fSc7OT8KwAZIJRvcOq6PZR4jmAkvmW1Ot+y6lNJmNqERK9rYAT42tZD1YmkhHaMcA2KEObA=="),
}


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


@dataclass
class Fade:
    """A gradient on the grid of an outline: from where to where, and its colors, each with how far along it is."""
    start: tuple[float, float]
    end: tuple[float, float]
    stops: list[tuple[float, int]]


def number(value: float) -> str:
    text = f"{value:.3f}".rstrip("0").rstrip(".").replace("-0.", "-.")
    return "0" if text in ("0", "-0") else text.removeprefix("0")


def outline(name: str, box, parts) -> str:
    """One entry of a C table. A layer with a fifth part, its color or its Fade, gives the outline colors of its own."""
    commands = "|".join("".join(c for c, _ in shape) for shape, *_ in parts)
    points = ",".join(number(n) for shape, *_ in parts for _, p in shape for n in p)
    covers = ",".join(f"{cover} | UI_OUTLINE_EVEN_ODD" if holes else f"{cover}" for _, cover, holes, *_ in parts)
    out = (f'    {{ "{name}", {{ 0, 0, {number(box[0])}, {number(box[1])} }}, 0, false, "{commands}",\n'
           f"      (const float[]){{ {points} }}, NULL, (const uint8_t[]){{ {covers} }}")
    inks = [p[4] for p in parts if len(p) == 5 and isinstance(p[4], (int, Fade))]
    if inks:
        out += f",\n      (const uint32_t[]){{ {','.join('0' if isinstance(i, Fade) else f'0x{i:06x}' for i in inks)} }}"
        fades = "".join(
            f" {{ {at}, {len(i.stops)}, {{ {number(i.start[0])}, {number(i.start[1])} }}, "
            f"{{ {number(i.end[0])}, {number(i.end[1])} }}, "
            f"{{ {', '.join(f'{{ {number(where)}, 0x{ink:06x} }}' for where, ink in i.stops)} }} }},"
            for at, i in enumerate(inks) if isinstance(i, Fade))
        if fades:
            out += f",\n      (const UiOutlineFade[]){{{fades} {{ 0 }} }}"
    return out + " },\n"


def table(head: str, entries: list[str], tail: str) -> str:
    return (head + '#include "../ui/mac/ui_outlines.h"\n\nstatic const UiOutline shapes[] = {\n' + "".join(entries)
            + "};\n\n" + tail)


def camel(slug: str) -> str:
    return "".join(part.capitalize() for part in re.split("[-_]", slug))


def wrapped(words: list[str], lead: str, gap: str) -> str:
    return "\n".join(textwrap.wrap(gap.join(words), 118, initial_indent=lead, subsequent_indent=lead,
                                   break_long_words=False, break_on_hyphens=False))
