#!/usr/bin/python3 -I
"""One sandboxed MCP tool with two fixed inputs. No provider text is compiled."""

import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile

SOURCES = {"compare": "compare.c", "subtract": "subtract.c"}
TOOL = dict(
    name="linux_check",
    description="Compile and test a signed integer comparison on Linux. Returns a fresh pass marker.",
    inputSchema=dict(type="object", required=["implementation"], additionalProperties=False,
                     properties=dict(implementation=dict(type="string", enum=list(SOURCES)))),
    annotations=dict(readOnlyHint=True, destructiveHint=False),
)


def build(implementation):
    with tempfile.TemporaryDirectory() as folder:
        binary = Path(folder) / "check"
        subprocess.run(["/usr/bin/cc", "-std=c11", "-fwrapv", "-Wall", "-Werror",
                        SOURCES[implementation], "check.c", "-o", binary],
                       timeout=5, capture_output=True, check=True)
        result = subprocess.run([binary], timeout=2, capture_output=True)
        passed = result.returncode == 0 and result.stdout == b"PASSED\n"
        message = "LINUX_PASS_" + secrets.token_hex(8) if passed else "Signed comparison failed"
        return dict(isError=not passed, content=[dict(type="text", text=message)])


if __name__ == "__main__":
    if sys.platform != "linux" or {"LIL_CODE_TOKEN", "LIL_CODE_MCP_TOKEN", "OPENAI_API_KEY",
                                   "ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"} & os.environ.keys():
        raise SystemExit(1)
    for line in sys.stdin:
        request = json.loads(line)
        method = request["method"]
        if method == "initialize":
            reply = dict(protocolVersion=request["params"]["protocolVersion"], capabilities={"tools": {}},
                         serverInfo=dict(name="linux-checker", version="1.0.0"))
        elif method == "notifications/initialized":
            continue
        elif method == "tools/list":
            reply = dict(tools=[TOOL])
        elif method == "tools/call" and request["params"]["name"] == TOOL["name"]:
            reply = build(**request["params"]["arguments"])
        else:
            raise SystemExit(1)
        print(json.dumps(dict(jsonrpc="2.0", id=request["id"], result=reply)), flush=True)
