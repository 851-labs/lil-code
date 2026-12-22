#!/usr/bin/env node
// Offline peer. Return the exact bytes of each prompt as safe ASCII so
// the app test can inspect stdin without sharing a side channel or log file.
import assert from "node:assert/strict"
import { createInterface } from "node:readline"

const args = process.argv.slice(2)
const send = frame => process.stdout.write(JSON.stringify(frame) + "\n")
assert.deepEqual(args.slice(0, 2), ["--restricted", "--strict-mcp-config"])
if (args[2] === "auth") {
  assert.deepEqual(args.slice(2), ["auth", "status", "--json"])
  send({loggedIn: true, authMethod: "claude.ai"})
} else {
  assert.ok(args.includes("-p") && args.includes("--no-session-persistence"))
  assert.ok(!args.includes("--resume") && !args.includes("--continue"))
  const i = args.indexOf("--session-id")
  const session = i < 0 ? "" : args[i+1]
  if (i >= 0) assert.match(session, /^[a-f0-9-]{36}$/)
  let turns = 0
  for await (const line of createInterface({input: process.stdin})) {
    assert.ok(session || turns === 0)
    const prompt = receive(JSON.parse(line), session)
    const current = prompt.split("\n\nCurrent request:\n").at(-1)
    const follow = turns++ > 0 || current !== prompt
    if (!respond(prompt, follow ? current : "", session || "private-ephemeral-session")) break
  }
}

function receive(request, session) {
  assert.equal(request.type, "user")
  assert.equal(request.session_id, session)
  assert.equal(request.message.role, "user")
  return request.message.content
}

function respond(prompt, follow, session_id) {
  const reply = Buffer.from(prompt, "utf8").toString("base64url")
  send({type: "system", subtype: "init", session_id, tools: [], mcp_servers: [], permissionMode: "dontAsk"})
  send({type: "stream_event", session_id, event: {
    type: "content_block_delta", index: 0, delta: {type: "text_delta", text: reply}
  }})
  if (prompt.endsWith("interrupt-me")) {
    setInterval(() => {}, 3000)
  } else if (follow === "disconnect") {
    // Flush the visible delta, then disconnect without waiting for EOF
    // on the manager's deliberately long-lived stdin pipe.
    process.stdout.end(() => process.exit(2))
    return false
  } else if (follow === "usage") {
    send({type: "rate_limit_event", session_id, rate_limit_info: {status: "rejected", rateLimitType: "five_hour"}})
    send({type: "assistant", session_id, error: "rate_limit",
          message: {content: [{type: "text", text: "private diagnostic"}]}})
  } else if (follow === "rate" || follow === "timeout") {
    send({type: "result", session_id, subtype: "success", is_error: true,
          api_error_status: prompt.endsWith("rate") ? 429 : 504, result: "private diagnostic"})
  } else {
    const failed = prompt.endsWith("fail-me")
    send({type: "result", session_id, subtype: failed ? "error_during_execution" : "success",
          is_error: failed, result: reply, stop_reason: "end_turn", permission_denials: []})
  }
  return true
}
