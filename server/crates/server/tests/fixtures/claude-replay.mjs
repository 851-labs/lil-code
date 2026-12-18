#!/usr/bin/env node
// Offline peer. Return the exact bytes of the sole prompt as safe ASCII so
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
  const lines = []
  for await (const line of createInterface({input: process.stdin})) lines.push(JSON.parse(line))
  assert.equal(lines.length, 1)
  const [request] = lines
  assert.equal(request.type, "user")
  assert.equal(request.session_id, "")
  assert.equal(request.message.role, "user")
  const prompt = request.message.content
  const reply = Buffer.from(prompt, "utf8").toString("base64url")
  const session_id = "private-ephemeral-session"
  send({type: "system", subtype: "init", session_id, tools: [], mcp_servers: [], permissionMode: "dontAsk"})
  send({type: "stream_event", session_id, event: {
    type: "content_block_delta", index: 0, delta: {type: "text_delta", text: reply}
  }})
  if (prompt.endsWith("interrupt-me")) {
    setInterval(() => {}, 3000)
  } else if (prompt.endsWith("\n\nCurrent request:\ndisconnect")) {
    // Close stdout after the visible delta, without a terminal frame.
    process.exitCode = 2
  } else if (prompt.endsWith("\n\nCurrent request:\nusage")) {
    send({type: "rate_limit_event", session_id, rate_limit_info: {status: "rejected", rateLimitType: "five_hour"}})
    send({type: "assistant", session_id, error: "rate_limit",
          message: {content: [{type: "text", text: "private diagnostic"}]}})
  } else if (prompt.endsWith("\n\nCurrent request:\nrate") || prompt.endsWith("\n\nCurrent request:\ntimeout")) {
    send({type: "result", session_id, subtype: "success", is_error: true,
          api_error_status: prompt.endsWith("rate") ? 429 : 504, result: "private diagnostic"})
  } else {
    const failed = prompt.endsWith("fail-me")
    send({type: "result", session_id, subtype: failed ? "error_during_execution" : "success",
          is_error: failed, result: reply, stop_reason: "end_turn", permission_denials: []})
  }
}
