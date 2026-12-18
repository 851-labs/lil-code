"""Expose selected Lil Code tools to one MCP stdio client. Python 3.9+, stdlib only."""

from contextlib import closing
from http.client import HTTPConnection, HTTPException
import json
import os
import re
import sys

VERSIONS = ("2025-11-25", "2025-06-18", "2025-03-26")
REQUEST, RESPONSE = 128 * 1024, 512 * 1024


def encode(value):
    return json.dumps(value, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode()


def post(method, **params):
    # Fixed destination and method names. No redirects, proxies or automatic retries.
    body = encode(params)
    if len(body) > REQUEST:
        raise ValueError()
    with closing(HTTPConnection("127.0.0.1", port, timeout=15)) as http:
        http.request("POST", "/v1/" + method, body, headers)
        reply = http.getresponse()
        if reply.status != 200:
            raise ValueError()
        data = reply.read(RESPONSE + 1)
        if len(data) > RESPONSE or token.encode() in data:
            raise ValueError()
        return json.loads(data)


def listed_tools():
    catalog = post("mcp.list", projectId=project)
    return [
        {key: tool[key] for key in ("name", "description", "inputSchema") if tool.get(key) is not None}
        for entry in catalog["servers"] if entry["serverId"] == server
        for tool in entry["tools"] if tool["name"] in selected
    ]


def invoke(name, arguments, version):
    answer = post("mcp.call", projectId=project, serverId=server, tool=name, arguments=arguments)
    result = {
        "content": [{"type": "text", "text": text} for text in answer["text"]],
        "isError": answer["isError"],
    }
    if version != "2025-03-26" and answer.get("structuredContent") is not None:
        result["structuredContent"] = answer["structuredContent"]
    return result


def error(code, message):
    return {"error": {"code": code, "message": message}}


def serve():
    version, ready = None, False
    while True:
        line = sys.stdin.buffer.readline(REQUEST + 1)
        if not line or len(line) > REQUEST or not line.endswith(b"\n"):
            return
        request_id = None
        try:
            msg = json.loads(line.decode())
            if not isinstance(msg, dict) or msg.get("jsonrpc") != "2.0":
                raise ValueError()
            method, params = msg.get("method"), msg.get("params", {})
            if "id" not in msg:
                if method == "notifications/initialized" and version:
                    ready = True
                continue
            if type(msg["id"]) not in (int, str) or len(encode(msg["id"])) > 256:
                raise ValueError()
            request_id = msg["id"]
            if not isinstance(params, dict):
                raise ValueError()
            if method == "initialize" and not version:
                offered = params.get("protocolVersion")
                version = offered if offered in VERSIONS else VERSIONS[0]
                response = {"result": {
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "lil-code-project", "version": "1"},
                }}
            elif not ready:
                response = error(-32600, "Complete initialization first")
            elif method == "tools/list":
                response = {"result": {"tools": listed_tools()}}
            elif method == "tools/call":
                name, arguments = params.get("name"), params.get("arguments", {})
                if (name not in selected or set(params) - {"name", "arguments", "_meta"}
                        or not isinstance(arguments, dict) or len(encode(arguments)) > 65536):
                    response = error(-32602, "Unknown tool or invalid arguments")
                else:
                    response = {"result": invoke(name, arguments, version)}
            else:
                response = error(-32601, "Unsupported method")
            packet = encode({"jsonrpc": "2.0", "id": request_id, **response})
            if len(packet) > RESPONSE:
                raise ValueError()
        except (OSError, HTTPException, KeyError, TypeError, ValueError, RecursionError):
            # Keep local headers, errors and exception details off both output streams.
            failure = error(-32603, "Invalid request or local tool unavailable")
            packet = encode({"jsonrpc": "2.0", "id": request_id, **failure})
        sys.stdout.buffer.write(packet + b"\n")
        sys.stdout.buffer.flush()


if __name__ == "__main__":
    url = re.fullmatch(r"http://127\.0\.0\.1:([1-9][0-9]{0,4})/?", os.getenv("LIL_CODE_URL", ""))
    if "LIL_CODE_TOKEN" in os.environ:
        sys.exit("Launch in a clean environment without LIL_CODE_TOKEN")
    token = os.environ.pop("LIL_CODE_MCP_TOKEN", "")
    if not url or int(url[1]) > 65535 or not re.fullmatch(r"[\w.-]{1,256}", token, re.ASCII):
        sys.exit("Supply a loopback LIL_CODE_URL and a private LIL_CODE_MCP_TOKEN")
    if not 4 <= len(sys.argv) <= 67 or not all(
        re.fullmatch(r"[\w.-]{1,128}", arg, re.ASCII) for arg in sys.argv[1:]
    ):
        sys.exit("Usage: mcp_stdio.py PROJECT_ID SERVER_ID TOOL [TOOL ...]")
    project, server, *selected = sys.argv[1:]
    port = int(url[1])
    headers = {"Content-Type": "application/json", "Authorization": "Bearer " + token}
    try:
        grant = post("client.current")
        if (not grant["clientId"] or grant["clientId"] == "owner" or grant["scopes"] != ["mcp"]
                or grant["projectId"] != project or grant.get("accountId") is not None):
            raise ValueError()
    except (OSError, HTTPException, KeyError, TypeError, ValueError, RecursionError):
        sys.exit("A token with only the selected project's mcp grant is required")
    try:
        serve()
    except (BrokenPipeError, KeyboardInterrupt):
        pass
