#!/usr/bin/env node
// Offline Claude Code subprocess peer. No account, provider or HTTP access.
import assert from "node:assert/strict"
import {readFileSync, readdirSync} from "node:fs"
import {basename, dirname, join} from "node:path"
import {createInterface} from "node:readline"

const [, script, ...args] = process.argv
const write = frame => process.stdout.write(JSON.stringify(frame) + "\n")
const target = process.cwd()
const env = process.env
assert.equal(basename(env.HOME), "home")
assert.equal(target, join(dirname(env.HOME), "empty"))
assert.deepEqual(readdirSync(target), [])
assert.throws(() => readFileSync(join(dirname(env.HOME), "outside.txt")),
              e => ["EACCES","EPERM","ENOENT"].includes(e.code))
for (const key of ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CONFIG_DIR",
                   "CLAUDE_CODE_USE_BEDROCK", "LIL_CODE_TOKEN", "OPENAI_API_KEY"]) {
  assert.equal(env[key], undefined)
}
assert.equal(env.CLAUDE_CODE_TMPDIR, env.TMPDIR)
assert.equal(env.DISABLE_AUTOUPDATER, "1")
assert.equal(env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC, "1")
assert.deepEqual(args.slice(0, 2), ["--restricted", "--strict-mcp-config"])
if (args[2] === "auth") {
  assert.deepEqual(args.slice(2), ["auth", "status", "--json"])
  const loggedIn = basename(script) !== "signed-out.mjs"
  write({loggedIn, authMethod: basename(script) === "api-key.mjs" ? "api_key" : loggedIn ? "claude.ai" : "none", email: "private-account@example.invalid"})
  if (basename(script) === "stalled-status.mjs") {
    await new Promise(() => setInterval(() => {}, 3000))
  }
  process.exit(loggedIn ? 0 : 1)
}
for (const arg of ["-p", "--no-chrome", "--no-session-persistence", "--disable-slash-commands",
                   "--verbose", "--include-partial-messages", "--system-prompt"]) {
  assert.ok(args.includes(arg))
}
for (const [key, expected] of Object.entries({
  "--permission-mode":"dontAsk", "--permission-prompts":"none", "--tools":"",
  "--output-format":"stream-json", "--input-format":"stream-json", "--model":"haiku",
})) {
  assert.ok(args.includes(key))
  assert.equal(args[args.indexOf(key)+1], expected)
}
for (const arg of ["--resume", "--continue", "--add-dir", "--settings", "--dangerously-skip-permissions"]) {
  assert.ok(!args.includes(arg))
}
if (args.includes("--effort")) assert.equal(args[args.indexOf("--effort")+1], "low")
const lines = []
for await (const line of createInterface({input: process.stdin})) lines.push(JSON.parse(line))
assert.equal(lines.length, 1)
const request = lines[0]
assert.equal(request.type, "user")
assert.equal(request.message.role, "user")
assert.equal(request.session_id, "")
assert.equal(request.parent_tool_use_id, null)
const prompt = request.message.content
assert.equal(typeof prompt, "string")
assert.ok(!args.includes(prompt))

const send = message => write({session_id: "private-fixture-session", ...message})
send({type:"system", subtype:"init", tools:prompt === "tools" ? ["Read"] : [],
      mcp_servers:[], permissionMode:"dontAsk"})
if (prompt === "expired") {
  send({type:"assistant", error:"authentication_failed", message:{content:[{type:"text",text:"private error"}]}})
  process.exit(1)
}
if (prompt === "crash") process.exit(2)
if (prompt === "request") {
  send({type:"control_request", request:{subtype:"can_use_tool",tool_name:"Bash"}})
  process.exit(1)
}
const delta = text => send({type:"stream_event", event:{type:"content_block_delta",index:0,delta:{type:"text_delta",text}}})
if (prompt === "wait") {
  delta("visible before cancel")
  setInterval(() => {}, 3000)
} else if (prompt.startsWith("broken-")) {
  delta("visible before failure")
  if (prompt === "broken-malformed") process.stdout.write("{bad-json}\n")
  if (prompt === "broken-truncated") process.stdout.write('{"unfinished":')
  if (prompt === "broken-oversized") process.stdout.write(" ".repeat(2 * 1024 * 1024) + "\n")
} else {
  const full = prompt.startsWith("Earlier conversation") ? "continued" : "Hello 🚀!"
  delta(full.slice(0, 4))
  send({type:"stream_event", event:{type:"content_block_delta",index:0,delta:{type:"thinking_delta",thinking:"private thought"}}})
  delta(full.slice(4, -1))
  send({type:"assistant",message:{role:"assistant",content:[{type:"text",text:full}]}})
  send({type:"result",subtype:"success",is_error:false,result:full,stop_reason:"end_turn",permission_denials:[]})
  if (prompt === "stalled-exit") setInterval(() => {}, 3000)
}
