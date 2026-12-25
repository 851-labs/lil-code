#!/usr/bin/env python3
"""Checks what the compiler doesn't: ./b style. It fails when a package has more of these than
scripts/style-allowance.json lets it have:

  long     a line of code over 120 characters. Prose is left out: a line that fits once the words
           inside its strings are taken out (code in ${} counts), and the lines of a triple-quoted string.
  params   a function with more than 8 parameters
  lint     a warning of `blood lint`. Its advice doesn't count.

./b style --shrink lowers the allowance to what is left. Nothing raises it.
"""
import collections
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ALLOWANCE = ROOT / "scripts/style-allowance.json"
# The engine follows upstream.
NOT_OURS = ("pkg/ui/", "pkg/abi/")
WIDEST = 120
MOST_PARAMS = 8


def ours(path):
    return path.startswith(("apps/", "pkg/")) and not path.startswith(NOT_OURS)


def package(path):
    return "/".join(path.split("/")[:2])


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


def findings():
    found = collections.defaultdict(list)
    for top in ("apps", "pkg"):
        for file in sorted((ROOT / top).rglob("*.blood")):
            path = file.relative_to(ROOT).as_posix()
            if not ours(path):
                continue
            source = file.read_text()
            code, prose = split(source)
            for n, (line, bare) in enumerate(zip(source.split("\n"), code.split("\n")), 1):
                comment = line.lstrip().startswith("//")
                if len(line) > WIDEST and n not in prose and (comment or len(bare) > WIDEST):
                    found[package(path), "long"].append(f"{path}:{n}: {len(line)} characters")
            for name, n, count in parameters(code):
                if count > MOST_PARAMS:
                    found[package(path), "params"].append(f"{path}:{n}: {name} takes {count} parameters")
    lint = subprocess.run([ROOT / "b", "lint"], capture_output=True, text=True)
    text = lint.stdout + lint.stderr
    if "lint[" not in text and lint.returncode:
        sys.exit(f"style: blood lint did not run\n{text[-2000:]}")
    for line in sorted(set(text.split("\n"))):
        m = re.match(r"([^\s:]+\.blood):\d+:\d+: warning lint\[", line)
        if m and ours(m[1]):
            found[package(m[1]), "lint"].append(line)
    return found


def main():
    found = findings()
    allowed = json.loads(ALLOWANCE.read_text()) if ALLOWANCE.exists() else None
    now = collections.defaultdict(dict)
    for (where, rule), all_ in sorted(found.items()):
        now[where][rule] = len(all_)
    if "--shrink" in sys.argv[1:]:
        if allowed is not None:
            now = {
                where: {rule: min(n, now.get(where, {}).get(rule, 0)) for rule, n in rules.items()}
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
    room = sum(n for rules in allowed.values() for n in rules.values())
    if failed:
        sys.exit(1)
    print(f"ok: style, {total} left of {room} allowed")
    if total < room:
        print("Lower the allowance with ./b style --shrink")


if __name__ == "__main__":
    main()
