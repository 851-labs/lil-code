"""What README.md and docs/ name and that isn't there: the rule `docs` of ./b style.

It checks files and folders, commands and scripts, options, environment variables, and names in the code. It can't tell
whether a sentence is true. A name in capitals that stands for something, as in `--out FOLDER`, isn't checked."""
import collections
import re
import subprocess

# What ./b hands on to the compiler.
COMPILER = {"build", "map", "lint", "show"}
CODE = {".blood", ".py", ".sh", ".m", ".h", ".inc", ".metal", ".swift"}
FILE = re.compile(r"[\w./-]+\.(?:blood|py|sh|txt|swift|m|h|inc|json|md)\b(?!\()")
OPTION = re.compile(r"(?<![\w-])(--[a-z][\w-]*|-[A-Za-z]\w{2,})")
VARIABLE = re.compile(r"\b(?:MISO|BLOOD)_[A-Z_]+\b")
STANDS_FOR = re.compile(r"[<>*]|(?:^|[/.])[A-Z]+(?=[/.]|$)")


def said(text):
    """Each piece of code in a document, as (line, code, whether a block has it)."""
    block = None
    for n, line in enumerate(text.split("\n"), 1):
        if line.startswith("```"):
            block = None if block is not None else line[3:].strip()
        elif block == "sh":
            yield n, line.split(" #")[0].strip(), True
        elif block is None:
            for one in re.findall(r"`([^`]+)`", line):
                yield n, one, False


class Names:
    """What the code has: every `a.b` it writes, the files that define a type, and the words of each file."""

    def __init__(self, sources):
        self.pairs, self.homes, self.words = set(), collections.defaultdict(list), {}
        for path, code in sources:
            self.pairs.update(re.findall(r"\b(\w+)\.(?=(\w+))", code))
            self.words[path] = set(re.findall(r"\w+", code))
            for name in re.findall(r"\b(?:struct|enum|service|trait) (\w+)", code):
                self.homes[name].append(path)
            for folder in path.split("/")[:-1]:
                self.homes[folder.replace("-", "_")].append(path)

    def has(self, name):
        """Whether some code writes the end of `chat.Desk.show`, or the file or the package of the one has the other."""
        *_, holder, item = name.split(".")
        return (holder, item) in self.pairs or any(item in self.words[path] for path in self.homes[holder])


def wrong(root, upstream="docs/ENGINE.md"):
    """What isn't there, as lines. `upstream` tells about names that only upstream has, so its names aren't checked."""
    listed = subprocess.run(["git", "ls-files", "-co", "--exclude-standard"], cwd=root, capture_output=True, text=True)
    files = {path for path in listed.stdout.split("\n") if (root / path).is_file()}
    ends = {path[at:] for path in files for at in range(len(path)) if at == 0 or path[at - 1] == "/"}
    folders = {path[:at] for path in files for at in range(len(path)) if path[at] == "/"}
    # Its own words, and those of its test, would make everything true.
    code = "\n".join((root / path).read_text(errors="replace") for path in files
                     if (path == "b" or "." + path.rsplit(".", 1)[-1] in CODE)
                     and path not in ("scripts/doc_claims.py", "scripts/style_tests.py"))
    words = set(re.findall(r"\w+", code))
    options = set(OPTION.findall(code))
    commands = COMPILER | {word for line in re.findall(r"^([\w |-]+)\)", (root / "b").read_text(), re.M)
                           for word in line.split(" | ")}
    names = Names((path, (root / path).read_text()) for path in files if path.endswith(".blood"))
    for doc in sorted(path for path in files if re.fullmatch(r"README\.md|docs/[^/]+\.md", path)):
        text = (root / doc).read_text()
        for n, line in enumerate(text.split("\n"), 1):
            if line.startswith("```blood"):
                yield f"{doc}:{n}: nothing compiles this code: name a file that shows the same"
            for link in re.findall(r"\]\(([^)#:]+)(?:#[^)]*)?\)", line):
                if not ((root / doc).parent / link).exists():
                    yield f"{doc}:{n}: there is no {link}"
        for n, one, in_block in said(text):
            where = f"{doc}:{n}"
            for name in FILE.findall(one):
                if name.startswith("../") or STANDS_FOR.search(name) or re.search(r"[<*]" + re.escape(name), one):
                    continue
                # `area.h` is a height.
                if name.endswith((".h", ".m")) and not re.search("[_/]", name):
                    continue
                if (in_block and "/" not in name) or name.startswith(("/", "build/")):
                    continue
                # A path can be opened as it stands. Only ENGINE.md starts in the engine's folder.
                if name in ends if "/" not in name else name in files or doc == upstream and f"pkg/ui/{name}" in files:
                    continue
                yield f"{where}: there is no {name}"
            folder = one.rstrip("/")
            if re.match(r"(?:apps|pkg|scripts|docs)/[\w/.-]+$", folder) and not STANDS_FOR.search(folder):
                if folder not in folders and folder not in ends:
                    yield f"{where}: there is no {folder}"
            command = re.match(r"\./b ([\w-]+)", one)
            if command and command[1] not in commands:
                yield f"{where}: ./b has no {command[1]}"
            for option in OPTION.findall(one):
                if option not in options and not one.startswith("git "):
                    yield f"{where}: nothing takes {option}"
            for variable in VARIABLE.findall(one):
                if variable not in words:
                    yield f"{where}: nothing reads {variable}"
            name = re.match(r"[A-Za-z_]\w*(?:\.\w+)+(?=\(|$)", one)
            if name and doc != upstream and not FILE.fullmatch(name[0]) and not STANDS_FOR.search(name[0]):
                if not names.has(name[0]):
                    yield f"{where}: nothing is called {name[0]}"
