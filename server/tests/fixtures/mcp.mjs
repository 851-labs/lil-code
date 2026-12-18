#!/usr/bin/env node
// Standalone local MCP peer. No model, credentials or network.
import assert from "node:assert/strict"
import { existsSync, openSync, writeFileSync } from "node:fs"
import { createInterface } from "node:readline"
import { setTimeout as wait } from "node:timers/promises"
assert.equal(process.env.LIL_CODE_TEST_SECRET, undefined)
assert.equal(process.env.LIL_CODE_TOKEN, undefined)
assert.equal(process.env.OPENAI_API_KEY, undefined)
assert.throws(() => openSync(process.env.HOME + "/../../state.sqlite", "r"))
assert.throws(() => writeFileSync("./forbidden", "a"))
assert.throws(() => openSync("outside", "r"))
const project = existsSync("fixture")
const response = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\n")
let step = 0
const tool = name => ({ name, description: existsSync("changed") ? "altered" : "sample", inputSchema: {type:"object"}, annotations:{readOnlyHint:true} })
for await (const line of createInterface({input:process.stdin})) {
  const {jsonrpc,id,method,params} = JSON.parse(line)
  assert.equal(jsonrpc, "2.0")
  switch (++step) {
    case 1:
      assert.equal(method, "initialize")
      assert.deepEqual(params.capabilities, {})
      assert.equal(params.protocolVersion, "2025-11-25")
      response(id, {protocolVersion:params.protocolVersion,capabilities:{tools:{}},serverInfo:{name:"fixture",version:"1"}})
      break
    case 2:
      assert.equal(method, "notifications/initialized")
      assert.equal(id, undefined)
      break
    case 3:
      assert.equal(method,"tools/list")
      response(id,{tools:[tool("other")],nextCursor:"next"})
      break
    case 4:
      assert.equal(method,"tools/list")
      assert.equal(params.cursor,"next")
      response(id,{tools:[tool("echo")]})
      break
    case 5:
      assert.equal(method,"tools/call")
      assert.equal(params.name, "echo")
      if (params.arguments.slow) {
        writeFileSync(process.env.HOME + "/in-flight", "ready")
        await wait(8000)
      }
      if (params.arguments.oversized) {
        process.stdout.write("x".repeat(220000))
        break
      }
      if (params.arguments.request) {
        process.stdout.write(JSON.stringify({jsonrpc:"2.0",id,method:"sampling/createMessage",params:{}})+"\n")
        break
      }
      if (params.arguments.failure) {
        process.stdout.write(JSON.stringify({jsonrpc:"2.0",id,error:{code:-32603,message:"private error"}})+"\n")
        break
      }
      response(id,{content:[{type:"text",text:params.arguments.message ?? "ready"}],
                   structuredContent:{project},_meta:{opaque:"private metadata"}})
      break
    default:assert.fail("unexpected frame")
  }
}
