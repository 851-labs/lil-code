"""Who uses each function, type and constant, as the compiler sees it: the rule `reach` of ./b style --reach.

Unlike the rule `bare`, which reads names, this one sees a method that is called on a value.
"""
import collections
import json
import re
import subprocess

ITEM = re.compile(
    r"^(?:@\w+(?:\([^)\n]*\))? )*(pub |priv )?(?:linear )?(fn|struct|enum|const|type|trait) ([\w.]+)", re.M
)
# The engine and ./b bench call these by their names.
CALLED_BY_NAME = re.compile(r"(?:main|hot_reload|bench_\w+)$")
# What one question to the compiler may hold.
AT_ONCE = 400


def items(sources):
    """Each item outside the tests, by its full name: how it is marked, what it is, its path and its line."""
    found = {}
    for path, code in sources.items():
        namespace = re.search(r"^namespace ([\w.]+)", code, re.M)
        if path.endswith("_tests.blood") or not namespace:
            continue
        for m in ITEM.finditer(code):
            mark, what, name = (m[1] or "").strip(), m[2], m[3]
            if CALLED_BY_NAME.match(name):
                continue
            # A method for a type of another package has the full name of that type already.
            full = name if name[0].islower() and "." in name else f"{namespace[1]}.{name}"
            found[full] = (mark, what, path, code.count("\n", 0, m.start()) + 1)
    return found


def promised(prose):
    """What a text names in code, as in `Desk.show` or `line()`: the interface of a package can come before its user."""
    return {re.sub(r"\(.*", "", one) for one in re.findall(r"`([\w.]+(?:\([^`]*\))?)`", prose)}


def is_promised(name, told):
    """Whether `told` has the full name, its end from the type on, or its package and its last part each by itself."""
    parts = name.split(".")
    ends = {".".join(parts[at:]) for at in range(len(parts) - 1)}
    return bool(ends & told) or ".".join(parts[:-1]) in told and parts[-1] in told


def callers(root, names):
    """What uses each of `names`, as (file, name)."""
    uses = {}
    for at in range(0, len(names), AT_ONCE):
        asked = [root / "b", "show", *names[at:at + AT_ONCE], "--callers", "--json"]
        run = subprocess.run(asked, capture_output=True, text=True)
        try:
            answer = json.loads(run.stdout)
        except json.JSONDecodeError:
            raise SystemExit(f"style: the compiler did not say who calls what\n{(run.stdout + run.stderr)[-2000:]}")
        for one in answer.get("items", []):
            uses[one["target"]] = {(c["file"], c["name"]) for c in one["callers"] if c.get("file")}
    return uses


def wrong(root, sources, package, is_app, engine={}, told=frozenset()):
    """The items that are more open or more closed than their use, and those without any, as (package, line). Nothing
    can use an app, so a `pub` there says nothing wrong. `engine` has the files that are not ours: they only claim
    callers. What is in `told` can be open, or wait for somebody to use it."""
    all_ = items(sources)
    used = callers(root, [*all_, *(items(engine).keys() - all_.keys())])
    # Where the compiler doesn't note the type of a value, a call of `x.look()` counts for every method `look`. So a
    # caller that more than one of them claims is no proof that this one is used.
    claims = collections.Counter((name.rsplit(".", 1)[-1], use) for name, uses in used.items() for use in uses)
    for name, (mark, what, path, line) in all_.items():
        if name not in used:
            raise SystemExit(f"style: the compiler doesn't know {name} of {path}:{line}")
        home, files = package(path), {file for file, _ in used[name]}
        others = {file for file in files if package(file) != home}
        last = name.rsplit(".", 1)[-1]
        sure = {file for file, who in used[name] if file in others and claims[last, (file, who)] == 1}
        # What a type is used for doesn't show who holds its values: a field or an answer can hand them on.
        method = what in ("fn", "const")
        says = None
        if (not files or mark == "pub" and not others) and is_promised(name, told):
            continue
        if not files:
            says = "nothing uses it: take it out"
        elif sure and mark != "pub":
            says = f"{min(sure)} uses it: make it `pub`"
        elif method and mark != "priv" and files == {path} and not (mark and is_app(home)):
            says = "only its own file uses it: make it `priv`"
        elif method and mark == "pub" and not others and not is_app(home):
            says = "only its own package uses it: leave out `pub`"
        if says:
            yield home, f"{path}:{line}: {name}: {says}"
