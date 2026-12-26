#!/usr/bin/env python3
"""Draws our own symbols from rounded strokes, for what no SF Symbol shows: pkg/interface_icons/own.c.

    python3 scripts/own_icons.py

They have the weights of SF Symbols, so they sit beside them. Units are those of pkg/ui/mac/ui_outlines.h.
"""
from math import hypot
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "pkg/interface_icons/own.c"
# Half a stroke at weight 0, and what each weight adds. Measured from the clock and the folder of macOS 27.
HALF, HALF_STEP = 3.8, 3.3
# How far the handles of a quarter circle reach.
BEND = 0.5523

# The middle of each stroke, and the box around them all, which goes to the middle of the icon.
SYMBOLS = {
    # An A of three sticks. The bar reaches past the legs, and they cross at the top.
    "miso.applications": ((0, -70, 80, 74), [((48, -66), (10, 0)), ((32, -66), (70, 0)), ((3.5, -20), (76.5, -20))]),
}


def stroke(a, b):
    """The points of a stroke with round ends, each as the place and its way out from there."""
    long = hypot(b[0] - a[0], b[1] - a[1])
    dx, dy = (b[0] - a[0]) / long, (b[1] - a[1]) / long
    points = []
    for end, (fx, fy) in ((b, (dx, dy)), (a, (-dx, -dy))):
        # Beside the end, around its tip, to the other side.
        sx, sy = fy, -fx
        for along, side in ((0, 1), (BEND, 1), (1, BEND), (1, 0), (1, -BEND), (BEND, -1), (0, -1)):
            points.append((end, (fx * along + sx * side, fy * along + sy * side)))
    return points


def number(v):
    # Adding zero turns a -0.0 into 0.
    return f"{round(v, 2) + 0.0:g}"


def main():
    rows = []
    for name, (box, strokes) in SYMBOLS.items():
        at, step = [], []
        for a, b in strokes:
            for end, way in stroke(a, b):
                at += [end[i] + way[i] * HALF for i in (0, 1)]
                step += [way[i] * HALF_STEP for i in (0, 1)]
        rows.append(
            f'    {{ "{name}", {{ {", ".join(map(str, box))} }}, 0, false, "{"MCCLCCZ" * len(strokes)}",\n'
            f'      (const float[]){{ {",".join(map(number, at))} }},\n'
            f'      (const float[]){{ {",".join(map(number, step))} }}, NULL, NULL, NULL }},\n')
    OUT.write_text(
        "// Our own symbols, by names that macOS doesn't know. Made by scripts/own_icons.py. Don't edit it.\n"
        '#include "../ui/mac/ui_outlines.h"\n\nstatic const UiOutline own[] = {\n' + "".join(rows) + "};\n\n"
        "__attribute__((constructor)) static void add_own(void) { ui_add_outlines(own, sizeof own / sizeof own[0]); }\n")


if __name__ == "__main__":
    main()
