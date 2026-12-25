#!/usr/bin/env python3
"""Open the app on a real server that's full of sample projects and
conversations. Build both first: scripts/bundle.sh release

Usage: scripts/demo.py [folder]

Everything stays in one folder. Run it again to go on where you were, or delete
the folder to start over. The server offers the Codex and Claude Code programs
it finds, but neither works until you connect an account in Settings.
"""

import json
import os
import plistlib
import secrets
import shutil
import signal
import subprocess
import sys
import time
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
APP = HERE / "target/release/Lil Code Rune.app"
DEFAULT = Path.home() / "Library/Application Support/Lil Code Rune Demo"


class Server:
    def __init__(self, root, home, flags=()):
        self.log = open(root / "server.log", "ab")
        env = {**os.environ, "HOME": str(home)}
        for name in ("LIL_CODE_URL", "LIL_CODE_TOKEN"):
            env.pop(name, None)
        self.child = subprocess.Popen(
            [PROGRAM, "serve", "--passphrase-stdin", "--print-token", "--profile", root / "profile", *flags],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.log, env=env, start_new_session=True,
        )
        self.child.stdin.write((root / "passphrase").read_bytes())
        self.child.stdin.flush()
        line = self.child.stdout.readline()
        if not line:
            sys.exit(f"The server didn’t start. See {root / 'server.log'}")
        ready = json.loads(line)
        self.url, self.token = ready["url"], ready["token"]

    def call(self, method, **input):
        env = {**os.environ, "LIL_CODE_URL": self.url, "LIL_CODE_TOKEN": self.token}
        done = subprocess.run([PROGRAM, "api", "call", method, "-"], input=json.dumps(input),
                              capture_output=True, text=True, env=env)
        if done.returncode:
            raise RuntimeError(f"{method}: {done.stderr or done.stdout}")
        return json.loads(done.stdout)

    def change(self, method, **input):
        return self.call(method, requestId=str(uuid.uuid4()), **input)

    def stop(self):
        self.child.send_signal(signal.SIGTERM)
        self.child.wait(20)


def git(folder, *words):
    names = ["-c", "user.name=Sam Rivera", "-c", "user.email=sam@example.com", "-c", "commit.gpgsign=false"]
    subprocess.run(["git", *names, *words], cwd=folder, check=True, capture_output=True)


def write(folder, files):
    for name, text in files.items():
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)


def repository(folder, commits, edits):
    folder.mkdir(parents=True)
    git(folder, "init", "-b", "main")
    for words, files in commits:
        write(folder, files)
        git(folder, "add", ".")
        git(folder, "commit", "-m", words)
    for branch in ("feature/search", "fix/slow-start"):
        git(folder, "branch", branch)
    write(folder, edits)


CART = '''export type Item = { id: string; name: string; cents: number; count: number }

export function total(items: Item[]): number {
  let sum = 0
  for (const item of items) {
    sum += item.cents * item.count
  }
  return sum
}

export function label(cents: number): string {
  return "$" + (cents / 100).toFixed(2)
}
'''
CART_NEW = '''export type Item = { id: string; name: string; cents: number; count: number }
export type Discount = { percent: number; minimum: number }

export function total(items: Item[], discount?: Discount): number {
  const sum = items.reduce((sum, item) => sum + item.cents * item.count, 0)
  if (!discount || sum < discount.minimum) return sum
  return Math.round(sum * (1 - discount.percent / 100))
}

export function label(cents: number, currency = "USD"): string {
  return new Intl.NumberFormat("en-US", { style: "currency", currency }).format(cents / 100)
}
'''
TEST = '''import { expect, test } from "vitest"
import { label, total } from "../src/cart"

const shirt = { id: "1", name: "Shirt", cents: 2500, count: 2 }

test("adds up every item", () => expect(total([shirt])).toBe(5000))
test("writes dollars", () => expect(label(5000)).toBe("$50.00"))
'''
WEATHER = '''from dataclasses import dataclass


@dataclass
class Forecast:
    city: str
    high: int
    low: int


def summary(forecast: Forecast) -> str:
    return f"{forecast.city}: {forecast.low}° to {forecast.high}°"
'''

SHOP = [
    ("Start the shop", {"README.md": "# Corner shop\n\nA small storefront.\n\n- `src/cart.ts` adds up a cart\n- `test/` holds the tests\n",
                        "package.json": '{\n  "name": "corner-shop",\n  "scripts": { "test": "vitest run" }\n}\n'}),
    ("Add the cart", {"src/cart.ts": CART, "test/cart.test.ts": TEST}),
    ("Add the page", {"src/page.tsx": 'import { label, total, type Item } from "./cart"\n\nexport function Page({ items }: { items: Item[] }) {\n  return <p>Total: {label(total(items))}</p>\n}\n'}),
]
SHOP_EDITS = {"src/cart.ts": CART_NEW, "src/discounts.ts": 'import type { Discount } from "./cart"\n\nexport const SPRING: Discount = { percent: 10, minimum: 4000 }\n'}

FORECAST = [
    ("Start the forecast tool", {"README.md": "# Forecast\n\nPrints today’s weather in one line.\n", "forecast/model.py": WEATHER}),
]
FORECAST_EDITS = {"README.md": "# Forecast\n\nPrints today’s weather in one line.\n\n```sh\npython -m forecast Lisbon\n```\n"}

# What people asked and what the agent wrote.
TALKS = [
    ("shop", "Add a discount to the cart", "Shop", True, [
        ("Can you add a percentage discount to the cart? It should only apply above a minimum.",
         "Yes. I added a `Discount` type and an optional second argument to `total`:\n\n```ts\nexport function total(items: Item[], discount?: Discount): number {\n  const sum = items.reduce((sum, item) => sum + item.cents * item.count, 0)\n  if (!discount || sum < discount.minimum) return sum\n  return Math.round(sum * (1 - discount.percent / 100))\n}\n```\n\n**What to know**\n\n- Below the minimum, the price doesn’t change.\n- The result is rounded to a whole cent.\n- Existing callers keep working, because the discount is optional."),
        ("What happens right at the minimum?",
         "The discount applies. The check is `sum < discount.minimum`, so a cart of exactly the minimum counts.\n\n| Cart | Minimum | Discount | Total |\n| --- | --- | --- | --- |\n| $39.99 | $40.00 | 10% | $39.99 |\n| $40.00 | $40.00 | 10% | $36.00 |\n| $50.00 | $40.00 | 10% | $45.00 |"),
        ("Great. Which tests should I add?",
         "Three would cover it:\n\n1. A cart one cent below the minimum\n2. A cart exactly at the minimum\n3. A total that needs rounding, such as 10% off $45.05\n\nThe third matters most. Without `Math.round`, the total would be 4054.5 cents."),
    ]),
    ("shop", "Why is the first page slow?", "Shop", False, [
        ("The first page takes about two seconds to load. Any idea why?",
         "Most of the wait is one request that blocks everything else.\n\n### What I found\n\n- The page waits for the full product list before it draws anything.\n- That list holds every product, but only 12 fit on the first screen.\n- Images start loading only after the list arrives.\n\n### What I’d change\n\n> Ask for the first 12 products, draw the page, then load the rest.\n\nThat should remove most of the delay without changing the design."),
        ("How risky is that?",
         "Low. Sorting already happens on the server, so the first 12 are the same 12 people see today. The one thing to check is the **“X products”** count, which now needs its own field in the reply."),
    ]),
    ("forecast", "Name the command", "Ideas", False, [
        ("What should the command be called?",
         "I’d go with `forecast`. It says what you get, it’s easy to type, and it matches the folder.\n\nI’d avoid `weather`, since other tools already use that name."),
    ]),
    ("forecast", "Support Fahrenheit", None, False, [
        ("Could it print Fahrenheit too?",
         "Yes. Keep Celsius in the data and convert only when printing:\n\n```python\ndef fahrenheit(celsius: int) -> int:\n    return round(celsius * 9 / 5 + 32)\n```\n\nThen add a `--units` option with `c` as the default."),
    ]),
]


def seed(server, root, home):
    work = root / "Projects"
    repository(work / "corner-shop", SHOP, SHOP_EDITS)
    repository(work / "forecast", FORECAST, FORECAST_EDITS)
    projects = {}
    for key, name in (("shop", "corner-shop"), ("forecast", "forecast")):
        made = server.change("project.register", path=str(work / name), name=name, trusted=True)
        projects[key] = made["projectId"]

    sections = {name: server.change("section.create", name=name)["sectionId"] for name in ("Shop", "Ideas")}
    folder = home / ".codex/sessions"
    folder.mkdir(parents=True, mode=0o700)
    for at, (project, title, section, pinned, messages) in enumerate(reversed(TALKS)):
        rows = [{"type": "session_meta", "payload": {
            "id": str(uuid.uuid4()), "cwd": str(work / {"shop": "corner-shop"}.get(project, project))}}]
        for prompt, answer in messages:
            for kind, text in (("user_message", prompt), ("agent_message", answer)):
                rows.append({"type": "event_msg", "payload": {"type": kind, "message": text}})
        path = folder / f"{at}.jsonl"
        path.write_text("\n".join(map(json.dumps, rows)))
        path.chmod(0o600)
        chosen = {"projectId": projects[project], "source": "codex", "path": path.name}
        seen = server.call("session.preview", **chosen)
        thread = server.change("session.import", **chosen, confirmShared=True,
                               previewDigest=seen["origin"]["previewDigest"])["threadId"]
        place(server, thread, title, section, pinned, sections)

    server.change("task.configure", enabled=True)
    server.change("task.create", projectId=projects["shop"], agent="fake", prompt="Summarize what changed this week",
                  paused=True, trigger={"kind": "schedule", "dueAt": int((time.time() + 86400) * 1000)})


def start(server):
    """Conversations on the built-in test agent, which can be answered and
    stopped. A restart would end them, so they come last."""
    projects = server.call("project.list")["projects"]
    shop = next(p["projectId"] for p in projects if p["name"] == "corner-shop")
    for title, prompt, access in (
        ("Try the test agent", "Type anything and I’ll repeat it. Type “ask”, “question” or “wait” alone to see an approval, a question or a long turn.", "read"),
        ("Asks which format to use", "question", "read"),
        ("Waits for your approval", "ask", "edit"),
        ("Still working", "wait", "read"),
    ):
        thread = server.change("thread.start", agent="fake", prompt=prompt, projectId=shop, access=access)["threadId"]
        place(server, thread, title, None, False, {})


def place(server, thread, title, section, pinned, sections):
    server.change("thread.update", threadId=thread, title=title)
    if pinned:
        server.change("thread.update", threadId=thread, placement={"kind": "pinned"})
    elif section:
        server.change("thread.update", threadId=thread,
                      placement={"kind": "section", "sectionId": sections[section]})


def bundle(root):
    """A copy whose app may use a throwaway folder and a given token."""
    copy = root / "Lil Code Rune Demo.app"
    shutil.rmtree(copy, ignore_errors=True)
    shutil.copytree(APP, copy)
    shutil.copy2(HERE / "target/release/lil-code-rune", copy / "Contents/MacOS/lil-code-rune")
    info = copy / "Contents/Info.plist"
    words = plistlib.loads(info.read_bytes())
    words["CFBundleIdentifier"] += ".demo"
    words["CFBundleName"] = "Lil Code Rune Demo"
    info.write_bytes(plistlib.dumps(words))
    subprocess.run(["codesign", "--force", "--sign", "-", copy], check=True, capture_output=True)
    return copy


def main():
    global PROGRAM
    root = Path(sys.argv[1] if len(sys.argv) > 1 else DEFAULT).expanduser().absolute()
    PROGRAM = APP / "Contents/MacOS/lil-code"
    # Only builds with checks on accept a throwaway folder.
    subprocess.run(["cargo", "--config", "profile.release.package.lil-code-rune.debug-assertions=true", "build",
                    "--locked", "--release", "-p", "lil-code-rune"], cwd=HERE, check=True)
    new = not (root / "seeded").exists()
    if new:
        if root.exists():
            sys.exit(f"{root} isn’t finished. Delete it, then run this again.")
        root.mkdir(parents=True, mode=0o700)
        root = root.resolve()
        (root / "passphrase").touch(0o600)
        (root / "passphrase").write_text(secrets.token_urlsafe(32) + "\n")
        home = root / "home"
        home.mkdir()
        server = Server(root, home)
        try:
            seed(server, root, home)
        finally:
            server.stop()
        (root / "seeded").touch()
    root = root.resolve()

    found = [(flag, shutil.which(name)) for flag, name in (("--codex", "codex"), ("--claude", "claude"))]
    flags = [word for flag, path in found if path for word in (flag, path)]
    server = Server(root, Path.home(), [*flags, "--provider-network"] if flags else [])
    if new:
        start(server)
    data = root / "app"
    data.mkdir(mode=0o700, exist_ok=True)
    (data / "connection.json").write_text(json.dumps(
        {"way": "address", "reconnect": True, "url": server.url, "tokenKept": True}))
    env = {"LIL_RUNE_SCRATCH": data, "LIL_CODE_URL": server.url, "LIL_CODE_TOKEN": server.token}
    words = [word for name, value in env.items() for word in ("--env", f"{name}={value}")]
    subprocess.run(["open", "-n", *words, bundle(root)], check=True)
    print(f"Opened. The server keeps running as process {server.child.pid}. Stop it with: kill {server.child.pid}")


if __name__ == "__main__":
    main()
