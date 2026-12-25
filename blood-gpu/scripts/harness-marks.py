#!/usr/bin/env python3
"""Turns the Mac app's harness symbol sets into the outlines the Metal client embeds.

Run it after a change to Harness.xcassets: python3 scripts/harness-marks.py

Every set holds three drawings, Ultralight, Regular and Black, whose points lie on straight lines. So the
Regular drawing and the way to Black say everything, for any weight.
"""
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SETS = ROOT / "macos/Packages/MisoMacUI/Sources/MisoMacUI/Resources/Harness.xcassets"
OUT = ROOT / "blood-gpu/pkg/ui/mac/harness_outlines_mac.inc"
WIDTHS = ROOT / "blood-gpu/pkg/kit/symbols/harness_widths.blood"
# How far a drawing may be off the straight line, in units of a hundredth of a point.
TOLERANCE = 0.002


def drawing(svg: str, weight: str) -> tuple[str, list[float], float]:
    """The commands, the coordinates and the width between the margins."""
    group = re.search(rf'<g id="{weight}-S" transform="matrix\(1 0 0 1 ([\d.]+) 696\)">(.*?)</g>', svg, re.S)
    left, right = (float(re.search(rf'id="{side}-margin-{weight}-S" x1="([\d.]+)"', svg)[1]) for side in ("left", "right"))
    assert group and float(group[1]) == left, weight
    path = "".join(re.findall(r' d="([^"]*)"', group[2]))
    commands = "".join(re.findall(r"[A-Za-z]", path))
    assert set(commands) <= set("MLCZ"), commands
    return commands, [float(n) for n in re.findall(r"-?[\d.]+", path)], right - left


def number(value: float) -> str:
    return f"{value:.3f}".rstrip("0").rstrip(".").replace("-0.", "-.").removeprefix("0") or "0"


def main() -> None:
    marks, widths = [], []
    for folder in sorted(SETS.glob("*.symbolset")):
        svg = next(folder.glob("*.svg")).read_text()
        light, regular, black = (drawing(svg, weight) for weight in ("Ultralight", "Regular", "Black"))
        assert light[0] == regular[0] == black[0], f"{folder.name}: the drawings don't match"
        off = max(abs((a + c) / 2 - b) for a, b, c in zip(light[1], regular[1], black[1]))
        assert off < TOLERANCE, f"{folder.name}: Regular is {off} off the middle"
        points = ",".join(number(b) for b in regular[1])
        steps = ",".join(number(c - b) for b, c in zip(regular[1], black[1]))
        width, step = number(regular[2]), number(black[2] - regular[2])
        widths.append(f'        "{folder.stem}" => ({regular[2]:.1f}, {black[2] - regular[2]:.3f})\n')
        marks.append(f'    {{ "{folder.stem}", {width}, {step}, "{regular[0]}",\n'
                     f"      (const float[]){{ {points} }},\n      (const float[]){{ {steps} }} }},\n")
    head = "// Made by scripts/harness-marks.py from the Mac app's Harness.xcassets. Don't edit it.\n"
    OUT.write_text(head + "static const HarnessMark harness_marks[] = {\n" + "".join(marks) + "};\n")
    WIDTHS.write_text("/// Made by scripts/harness-marks.py. Don't edit it.\nnamespace kit\n\n"
                      "/// How wide a mark is at Regular with its margins, in hundredths of a point size, and how much Black adds.\n"
                      "fn harness_width(resource: str) -> (f32, f32) {\n    match resource {\n"
                      + "".join(widths) + "        _ => (0.0, 0.0)\n    }\n}\n")
    print(f"{len(marks)} marks, {OUT.stat().st_size // 1024} KB")


main()
