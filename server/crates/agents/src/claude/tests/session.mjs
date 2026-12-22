#!/usr/bin/env node
// An offline bidirectional Claude peer. It keeps no state outside its pipes.
import assert from "node:assert/strict"
import {readdirSync} from "node:fs"
import {createInterface} from "node:readline"

const args = process.argv.slice(2)
const send = value => process.stdout.write(JSON.stringify(value) + "\n")
assert.deepEqual(args.slice(0, 2), ["--restricted", "--strict-mcp-config"])
assert.deepEqual(readdirSync(process.cwd()), [])
assert.equal(process.env.ANTHROPIC_API_KEY, undefined)
if (args[2] === "auth") {
  assert.deepEqual(args.slice(2), ["auth", "status", "--json"])
  send({loggedIn:true, authMethod:"claude.ai", userId:"fixture-user", accountId:"fixture-account",
        accountUuid:"fixture-uuid", orgId:"fixture-org", email:"fixture@example.invalid"})
  process.exit(0)
}

const option = key => {
  assert.ok(args.includes(key))
  return args[args.indexOf(key)+1]
}
const session_id = option("--session-id")
assert.match(session_id, /^[0-9a-f-]{36}$/)
assert.ok(args.includes("--no-session-persistence"))
assert.ok(!args.includes("--resume") && !args.includes("--continue"))
assert.equal(option("--tools"), "")
assert.equal(option("--permission-mode"), "dontAsk")
assert.equal(option("--permission-prompts"), "none")

const lines = createInterface({input:process.stdin})[Symbol.asyncIterator]()
const next = async () => JSON.parse((await lines.next()).value)
const frame = data => send({session_id,...data})
let sequence = 0
async function mcp(method, params) {
  const request_id = "callback-" + ++sequence
  const message = {jsonrpc:"2.0", method, params}
  if (!method.startsWith("notifications/")) message.id = sequence
  send({type:"control_request", request_id, request:{subtype:"mcp_message", server_name:"lilcode", message}})
  const {response} = await next()
  assert.equal(response.request_id, request_id)
  assert.equal(response.subtype, "success")
  return response.response.mcp_response.result
}

let tools = []
let mcp_servers = []
if (args.includes("--mcp-config")) {
  const init = await next()
  assert.equal(init.request.subtype, "initialize")
  send({type:"control_response", response:{request_id:init.request_id, subtype:"success",
    response:{current_permission_mode:"dontAsk"}}})
  await mcp("initialize", {protocolVersion:"2025-11-25"})
  await mcp("notifications/initialized", {})
  tools = (await mcp("tools/list", {})).tools.map(t => "mcp__lilcode__" + t.name).sort()
  assert.deepEqual(tools, args.slice(args.indexOf("--allowedTools")+1, args.indexOf("--mcp-config")))
  mcp_servers = [{name:"lilcode", source:"sdk", status:"connected"}]
}
for (let turn=1; ; turn++) {
  const request = await next()
  assert.equal(request.type, "user")
  assert.equal(request.session_id, session_id)
  assert.equal(request.parent_tool_use_id, null)
  const prompt = request.message.content
  const answer = turn + ":" + prompt
  if (prompt !== "missing-init") {
    frame({type:"system", subtype:"init", tools, mcp_servers, permissionMode:"dontAsk",
           session_id:prompt === "wrong-session" ? "other" : session_id})
  }
  if (tools.length) {
    const id = prompt === "replayed" ? "t1" : "t"+turn
    const name = ["pending","allow","deny"].includes(prompt) ? "create_file" : "read_file"
    const input = name === "create_file" ? {path:"note",text:"draft"} : {path:"note"}
    const call = {id, type:"tool_use", name:"mcp__lilcode__"+name, input}
    frame({type:"assistant", message:{role:"assistant",content:[call]}})
    const result = await mcp("tools/call", {name, arguments:input, _meta:{"claudecode/toolUseId":id}})
    assert.equal(result.isError, prompt === "deny")
    assert.equal(result.content[0].text, "host reply")
    frame({type:"user", message:{role:"user",content:[{type:"tool_result",tool_use_id:id,content:"untrusted"}]}})
  }
  frame({type:"stream_event",event:{type:"content_block_delta",delta:{type:"text_delta",text:answer}}})
  const result = {session_id,type:"result",subtype:"success",is_error:false,result:answer,stop_reason:"end_turn"}
  if (prompt === "trailing") {
    // One atomic write places a stale frame behind the valid terminal one.
    process.stdout.write(JSON.stringify(result)+"\n"+JSON.stringify(result)+"\n")
  } else {
    send(result)
  }
}
