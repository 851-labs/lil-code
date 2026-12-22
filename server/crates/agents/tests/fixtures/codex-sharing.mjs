#!/usr/bin/env node
// A completely offline app-server. Process-local barriers prevent a serial
// worker (or independent processes) from passing the multiplexing test.
import assert from "node:assert/strict"
import { randomUUID } from "node:crypto"
import { appendFileSync, existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs"
import { createInterface } from "node:readline"

assert.equal(process.argv[2], "app-server")
assert.ok(process.argv.includes('cli_auth_credentials_store="ephemeral"'))
for (const name of ["OPENAI_API_KEY", "CODEX_API_KEY", "LIL_CODE_TOKEN"]) {
  assert.equal(process.env[name], undefined)
}
const config = {features:{}}
for (const arg of process.argv.slice(3)) {
  const [key, value] = arg.split("=")
  if (!value) continue
  if (key.startsWith("features.")) config.features[key.slice(9)] = JSON.parse(value)
  else config[key] = JSON.parse(value)
}

const send = frame => process.stdout.write(JSON.stringify(frame) + "\n")
const notify = (method, params) => send({method, params})
const worker = randomUUID() // Unlike a PID, unique even in nested PID namespaces.
const cwd = process.cwd()
const sandbox = {type:"readOnly",networkAccess:false}
const calls = new Set(), threads = new Map(), held = new Map(), tools = new Map()
let initialized = false, loggedIn = false

function delta(t, text) {
  notify("item/agentMessage/delta", {...t.ids, itemId:"shared", delta:text})
}
function end(t, status) {
  notify("turn/completed", {threadId:t.ids.threadId, turn:{id:t.ids.turnId,status}})
}
function finish(t) {
  notify("item/completed", {...t.ids, item:{id:"shared", type:"agentMessage", text:t.text}})
  end(t, "completed")
}

function read(t) {
  const tool = {id:"call",type:"dynamicToolCall",tool:"read_file",
    arguments:{path:"sample.txt"},status:"inProgress"}
  notify("item/started", {...t.ids,item:tool})
  const callback = randomUUID()
  tools.set(callback,{...t,tool})
  send({id:callback,method:"item/tool/call",params:{...t.ids,callId:tool.id,
    tool:tool.tool,arguments:tool.arguments}})
}

function batch(t) {
  assert.ok(!held.has(t.label))
  held.set(t.label, t)
  if (t.phase === "pause") {
    // Emit neither prefix until both turn/start acknowledgments have arrived.
    if (held.size === 2) {
      for (const item of held.values()) delta(item, item.text)
    }
    return
  }
  if (held.size !== 4) return
  const group = [...held.values()]
  held.clear()
  if (t.phase === "crash") {
    for (const item of group) delta(item, item.text)
    process.stdout.end(() => process.exit(2))
    return
  }
  for (let i = 0; i < group.length; i++) {
    const current = group[i], other = group[(i + 1) % group.length]
    assert.equal(current.phase, t.phase)
    // A valid thread and a valid turn, but for different conversations.
    delta({ids:{...current.ids,turnId:other.ids.turnId}}, "WRONG")
    delta(current, current.label + " ")
  }
  for (const item of group.reverse()) finish(item)
}

for await (const line of createInterface({input:process.stdin})) {
  const {id, method, params:p, result} = JSON.parse(line)
  const ok = (result={}) => send({id,result})
  if (!method) {
    const t = tools.get(id)
    assert.ok(t && result.success)
    const file = JSON.parse(result.contentItems[0].text)
    const expected = {source:"private-project-content",hold:"still-authorized"}
    assert.equal(file.text, expected[t.phase] ?? t.label)
    notify("item/completed", {...t.ids,item:{...t.tool,status:"completed"}})
    tools.delete(id)
    finish(t)
    continue
  }
  if (id !== undefined) {
    assert.ok(!calls.has(id), "duplicate RPC id")
    calls.add(id)
  }
  if (method === "initialize") {
    assert.ok(!initialized)
    initialized = true
    ok({userAgent:"sharing-test"})
  } else if (method === "initialized") {
    assert.ok(initialized)
  } else if (method === "config/read") {
    assert.equal(p.cwd,cwd)
    assert.deepEqual(readdirSync(cwd), [])
    ok({config})
  } else if (method === "account/login/start") {
    assert.ok(!loggedIn && p.type === "apiKey" && p.apiKey === "offline-sharing-fixture")
    loggedIn = true
    ok({type:"apiKey"})
    notify("account/login/completed", {loginId:null,success:true,error:null})
  } else if (method === "account/read") {
    assert.ok(loggedIn && p.refreshToken === false)
    ok({account:{type:"apiKey"},requiresOpenaiAuth:true})
  } else if (method === "thread/start" || method === "thread/resume") {
    assert.ok(loggedIn && p.cwd === cwd && p.sandbox === "read-only")
    const resumed = method === "thread/resume"
    const key = resumed ? p.threadId : "native-" + randomUUID()
    assert.match(key, /^native-[a-f0-9-]{36}$/)
    assert.ok(!threads.has(key))
    const path = process.env.HOME + "/" + key
    const previous = resumed ? readFileSync(path, "utf8") : null
    const thread = {id:key,cwd,model:p.model ?? "default",modelProvider:"openai",
      environments:[],ephemeral:!!p.ephemeral}
    const names = p.dynamicTools?.map(tool => tool.name).sort() ?? []
    threads.set(key, {thread,previous,path,names,phase:resumed ? "cold" : "seed"})
    ok({thread,model:thread.model,modelProvider:"openai",cwd,sandbox,
        approvalPolicy:"never",approvalsReviewer:"user",isolatedDynamicTools:!!p.dynamicTools})
  } else if (method === "thread/settings/update") {
    assert.ok(threads.has(p.threadId))
    assert.deepEqual(p.sandboxPolicy,sandbox)
    ok()
  } else if (method === "thread/read") {
    ok({thread:threads.get(p.threadId).thread})
  } else if (method === "turn/start") {
    const chat = threads.get(p.threadId)
    assert.equal(p.model, chat.thread.model)
    assert.deepEqual(p.sandboxPolicy,sandbox)
    const [history,current] = p.input[0].text.split("\n\nCurrent request:\n")
    const prompt = current ?? history
    assert.match(prompt, /^(seed|hot|cold|crash|pause|continue|probe|read|source|hold|lower|again) [a-z]+$/)
    const [phase,label] = prompt.split(" ")
    if (phase === "lower") {
      assert.equal(chat.phase, "seed")
      const prior = JSON.parse(history.replace("Earlier conversation (JSON):\n", ""))
      assert.equal(prior.turns.length, 1)
      assert.equal(prior.turns[0].length, 2)
      const [user,assistant] = prior.turns[0]
      assert.deepEqual(user, {role:"user",text:"source alpha"})
      assert.equal(assistant.role, "assistant")
      assert.match(assistant.text, /^source alpha [0-9a-f-]+$/)
      for (const hidden of ["sample.txt","private-project-content","read_file","hold beta"]) {
        assert.ok(!history.includes(hidden))
      }
    } else assert.equal(current, undefined)
    if (phase === "lower" || phase === "again") {
      assert.ok(!chat.thread.ephemeral && !existsSync(process.env.HOME + "/project-state"))
      assert.deepEqual(chat.names, [])
      if (phase === "again") assert.equal(chat.previous, label)
    }
    // Count actual deliveries independently from the server's receipts.
    // Replaying a prompt after losing the process changes this sequence.
    const trace = process.env.HOME + "/seen-" + label
    appendFileSync(trace, phase + "\n")
    if (phase === "cold") assert.match(readFileSync(trace,"utf8"), /^seed\n(hot|crash)\ncold\n$/)
    if (phase === "continue") assert.equal(readFileSync(trace,"utf8"), "pause\ncontinue\n")
    if (phase === "continue" || chat.previous !== null) assert.equal(chat.previous,label)
    if (phase === "crash") assert.equal(chat.phase,"hot")
    if (["seed","hot","cold"].includes(phase)) assert.equal(chat.phase,phase)
    if (!chat.thread.ephemeral && chat.previous === null) {
      writeFileSync(chat.path,label,{flag:"wx"})
      chat.previous = label
    }
    chat.phase = "hot"
    const ids = {threadId:p.threadId,turnId:"turn-" + randomUUID()}
    const t = {ids,phase,label,text:prompt + " " + worker}
    if (["seed","hot","cold"].includes(phase)) delta(t, phase + " ")
    ok({turn:{id:ids.turnId,status:"inProgress",items:[]}})
    if (["probe","continue","lower","again"].includes(phase)) finish(t)
    else if (["read","source","hold"].includes(phase)) {
      assert.ok(chat.thread.ephemeral)
      assert.deepEqual(chat.names, ["list_files","read_file","search_files"])
      writeFileSync(process.env.HOME + "/project-state","")
      if (phase === "hold") {
        held.set(label,t)
        delta(t,t.text)
      } else read(t)
    } else batch(t)
  } else if (method === "turn/steer") {
    const waiting = held.get("beta")
    assert.equal(waiting.phase,"hold")
    assert.equal(p.threadId, waiting.ids.threadId)
    assert.equal(p.expectedTurnId, waiting.ids.turnId)
    assert.equal(p.input[0].text,"release")
    ok({turnId:waiting.ids.turnId})
    held.delete("beta")
    read(waiting)
  } else if (method === "turn/interrupt") {
    const cancelled = held.get("alpha"), other = held.get("beta")
    assert.deepEqual(p,cancelled.ids)
    ok()
    end(cancelled,"interrupted")
    finish(other)
    held.clear()
  } else assert.fail("unexpected app-server method")
}
