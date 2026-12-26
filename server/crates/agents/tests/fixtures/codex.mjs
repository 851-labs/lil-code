#!/usr/bin/env node
// Scripted Codex v2 peer. No provider, configuration files or network.
import assert from "node:assert/strict"
import { appendFileSync, existsSync, openSync, readdirSync } from "node:fs"
import { createInterface } from "node:readline"

assert.equal(process.argv[2], "app-server")
assert.ok(process.argv.slice(3).includes('cli_auth_credentials_store="ephemeral"'))
for (const key of ["OPENAI_API_KEY", "CODEX_API_KEY", "MISO_TOKEN"]) {
  assert.equal(process.env[key], undefined)
}

const write = (frame) => process.stdout.write(JSON.stringify(frame) + "\n")
const notify = (method, params) => write({method, params})
let resumed = false, missing = false, threadId, cwd, sandbox, pending, prompt, authenticated = false
let model, names = [], dynamic, verified = false, updated = false
let configured = false, accountChecked = false
let turnId, turns = 0
const calls = new Set()
// Multiple sequential chats can use this peer. The sharing fixture adds
// simultaneous turns and deliberately out-of-order notifications.
const chats = new Map()
const home = process.env.HOME
async function waitFor(file) {
  const deadline = Date.now() + 6000
  while (!existsSync(home + "/" + file)) {
    assert.ok(Date.now() < deadline)
    await new Promise(resolve => setTimeout(resolve, 10))
  }
}
const context = () => ({threadId, turnId})
const finish = (status = "completed") =>
  notify("turn/completed", {threadId, turn: {id: turnId, status}})
const delta = text => notify("item/agentMessage/delta", {...context(), itemId:"m", delta:text})
function reply(text) {
  notify("item/completed", {...context(), item:{id:"m", type:"agentMessage", text}})
  finish()
}
// Replies to these follow-ups fail in the original session. A user retry
// should submit the one original prompt in a fresh process and thread.
async function failureCase() {
  if (!resumed) {
    appendFileSync(process.env.HOME + "/retry-attempts", "start\n")
    return reply("recovered")
  }
  const error = codexErrorInfo => ({
    message:"private provider error: unauthorized HTTP 429",
    additionalDetails:"local-synthetic-test-key",
    codexErrorInfo,
  })
  const failed = info => notify("turn/completed", {
    threadId, turn:{id:turnId, status:"failed", error:error(info)}
  })
  const report = (info, willRetry, ids = context()) =>
    notify("error", {...ids, willRetry, error:error(info)})
  switch (prompt) {
    case "failure-expired":
      return failed("unauthorized")
    case "failure-signed-out":
      notify("account/updated", {authMode:null, planType:null, reason:null})
      return failed(null)
    case "failure-usage":
      report("usageLimitExceeded", false)
      return failed(null)
    case "failure-rate":
      report("usageLimitExceeded", false)
      return failed("rateLimitExceeded")
    case "failure-http":
      return failed({responseTooManyFailedAttempts:{httpStatusCode:429}})
    case "failure-stale":
      report("unauthorized", false, {...context(), turnId:"old"})
      report("usageLimitExceeded", false, {...context(), threadId:"wrong"})
      return failed(null)
    case "failure-unknown":
      report("rateLimitExceeded", true)
      return failed(null)
    case "failure-transient":
      report("rateLimitExceeded", true)
      return reply("continued")
    case "failure-interrupted":
      delta("safe partial 🎯 local-synthetic-")
      return finish("interrupted")
    case "failure-timeout":
      delta("safe partial 🎯 local-synthetic-")
      await new Promise(resolve => setTimeout(resolve, 100))
      return failed({responseStreamDisconnected:{httpStatusCode:504}})
    default:
      assert.fail("Unknown failure case")
  }
}
function request() {
  const params = {...context(), itemId:"a", reason:"Verify this task", startedAtMs:1}
  let method = prompt.startsWith("ask-file") ? "item/fileChange/requestApproval" : "item/commandExecution/requestApproval"
  if (!prompt.startsWith("ask-file")) Object.assign(params, {command:"make test", cwd, availableDecisions:["accept","decline"]})
  if (prompt === "ask-stdin") params.kind = "writeStdin"
  if (prompt === "ask-root") params.grantRoot = cwd
  if (prompt === "ask-stale") params.turnId = "old"
  if (prompt === "ask-session") params.availableDecisions = ["acceptForSession","decline"]
  if (prompt === "ask-network") params.networkApprovalContext = {host:"example.test",protocol:"https"}
  if (prompt === "ask-broad") {
    method = "item/permissions/requestApproval"
    params.permissions = {network:{enabled:true}}
  }
  if (prompt === "ask-unknown") method = "future/approval"
  pending = "provider-ask-" + turns
  write({id:pending, method, params})
}

let projectCalls = 0
function project(tool, args) {
  pending = "provider-tool-" + ++projectCalls
  dynamic = {id:"a" + projectCalls,type:"dynamicToolCall",tool,arguments:args,status:"inProgress"}
  notify("item/started", {...context(),item:dynamic})
  write({id:pending,method:"item/tool/call",params:{...context(),callId:dynamic.id,tool,arguments:args}})
}

// Count actual deliveries, including a prompt repeated after a process dies.
// Only fixed fixture labels and a process-local sequence go into the trace.
const trace = label => appendFileSync(home + "/deliveries", turns + " " + label + "\n")
async function recovery(input) {
  switch (prompt) {
    case "recover-seed":
      trace("seed")
      return reply("ready")
    case "recover-stream":
      trace("stream")
      for (let i = 0; i < 320; i++) delta("x")
      return reply("x".repeat(320))
    case "recover-denied":
      trace("unauthorized")
      assert.fail("A rejected login must not receive the prompt")
    case "recover-redact":
      trace("redact")
      delta("before changed-")
      return reply("before changed-fixture-key after")
    case "recover-idle":
      openSync(home + "/lease", "w")
      trace("idle")
      reply("done")
      await waitFor("disconnect")
      process.exit(2)
    case "recover-pending":
    case "recover-write":
      trace(prompt === "recover-pending" ? "pending" : "write")
      delta("before the crash")
      project("create_file", {path:"recovery.txt",text:"written once\n"})
      if (prompt === "recover-pending") {
        await waitFor("disconnect")
        process.exit(2)
      }
      return
    case "recover-next":
      trace("next")
      assert.equal(input.split("recover-next").length, 2)
      if (names.length) {
        const [history, current] = input.split("\n\nCurrent request:\n")
        assert.equal(current, prompt)
        const previous = JSON.parse(history.replace("Earlier conversation (JSON):\n", ""))
        assert.deepEqual(previous.turns, [[{role:"user",text:"recover-seed"},{role:"assistant",text:"ready"}]])
      } else {
        assert.ok(resumed)
        assert.equal(input, prompt)
      }
      return reply("continued")
    default:
      assert.fail("Unexpected recovery case")
  }
}

function plan(status) {
  notify("turn/plan/updated",{...context(),explanation:null,plan:[{step:"Check sample",status}]})
}
function question() {
  const first = {id:"private-field",header:"Scope",question:"Choose a format",isOther:false,isSecret:false,
    options:[{label:"Brief",description:"Short"},{label:"Detailed",description:"Long"}]}
  const second = {id:"notes",header:"Notes",question:"Any notes?",isOther:true,isSecret:false,options:null}
  const params = {...context(),itemId:"private-item",isBlocking:true,autoResolutionMs:null,questions:[first,second]}
  if (prompt === "question-stale") params.turnId = "old"
  if (prompt === "question-extra") first.extra = true
  if (prompt === "question-secret") first.isSecret = true
  if (prompt === "question-duplicate") second.id = first.id
  if (prompt === "question-key") { first.header = "local-synthetic-"; first.question = "test-key" }
  if (prompt === "question-mcp") first.id = "mcp_tool_call_approval_123"
  if (prompt === "question-grant") first.id = "codex-mcp-conversation-grant-123"
  if (prompt === "question-expire") params.autoResolutionMs = 100
  if (prompt === "question") {
    notify("turn/plan/updated",{...context(),turnId:"old",plan:[{step:"WRONG",status:"pending"}]})
    notify("turn/plan/updated",{...context(),explanation:"local-synthetic-",plan:[{step:"test-key",status:"pending"}]})
    plan("inProgress")
    delta("before local-synthetic-")
    delta("test-key after")
  }
  pending = "private-request-" + turns
  write({id:pending,method:"item/tool/requestUserInput",params})
  if (prompt === "question-withdrawn") {
    awaitWithdrawal()
  }
}
function awaitWithdrawal() {
  setTimeout(() => {
    notify("serverRequest/resolved",{threadId,requestId:pending})
    pending = undefined
    reply("withdrawn")
  },100)
}

for await (const line of createInterface({input:process.stdin})) {
  const {id, method, params, result, error} = JSON.parse(line)
  const ok = (result={}) => write({id, result})
  if (method && id !== undefined) {
    assert.ok(!calls.has(id), "duplicate RPC id")
    calls.add(id)
  }
  if (missing && ["thread/start", "thread/resume", "thread/settings/update", "turn/start"].includes(method)) {
    appendFileSync(process.env.HOME + "/resume-attempts", method + "\n")
  }
  if (method === "initialize") {
    assert.equal(params.capabilities.experimentalApi,true)
    ok({userAgent:"test"})
  } else if (method === "initialized") {
    assert.equal(id,undefined)
  } else if (method === "config/read") {
    assert.equal(pending, undefined)
    configured = true
    dynamic = undefined
    updated = verified = accountChecked = false
    cwd = params.cwd
    assert.equal(cwd, process.cwd())
    assert.deepEqual(readdirSync(cwd), [])
    missing = existsSync(home + "/missing-session")
    const config = {features:{}}
    assert.ok(process.argv.includes("--strict-config"))
    assert.ok(process.argv.includes("--stdio"))
    for (const arg of process.argv.slice(3)) {
      const [key, value] = arg.split("=")
      if (!value) continue
      if (key.startsWith("features.")) config.features[key.slice(9)] = JSON.parse(value)
      else config[key] = JSON.parse(value)
    }
    ok({config})
  } else if (method === "account/read") {
    assert.ok(configured && authenticated && !accountChecked && turns > 0)
    assert.deepEqual(params, {refreshToken:false})
    accountChecked = true
    ok({account:{type:"apiKey"},requiresOpenaiAuth:true})
  } else if (method === "account/login/start") {
    assert.ok(configured)
    assert.equal(authenticated, false)
    assert.equal(params.type,"apiKey")
    assert.ok(params.apiKey.length > 0)
    if (params.apiKey === "gated-expired-local-synthetic-test-key") await waitFor("release-login")
    if (["expired-local-synthetic-test-key", "gated-expired-local-synthetic-test-key"].includes(params.apiKey)) {
      if (existsSync(home + "/deliveries")) trace("rejected")
      notify("account/login/completed", {loginId:null, success:false, error:"private provider error"})
      ok({type:"apiKey"})
      continue
    }
    if (params.apiKey === "local-invalid-test-key") {
      write({id,error:{code:-32000,message:"private provider error"}})
      continue
    }
    if (params.apiKey === "fixture-refreshing") {
      ok({type:"apiKey"})
      setTimeout(() => {
        authenticated = accountChecked = true
        notify("account/login/completed", {loginId:null, success:true, error:null})
      }, 50)
      continue
    }
    if (params.apiKey === "fixture-other-login") {
      ok({type:"apiKey"})
      notify("account/login/completed", {loginId:"another", success:true, error:null})
      continue
    }
    if (params.apiKey === "changed-fixture-key") trace("rotated")
    authenticated = true
    accountChecked = true
    ok({type:"apiKey"})
    notify("account/login/completed",{loginId:null, success:true,error:null})
  } else if (method === "thread/start" || method === "thread/resume") {
    assert.ok(authenticated && accountChecked)
    if (turns) {
      assert.equal(!!params.dynamicTools, names.length > 0, "a worker cannot change tool access")
    }
    resumed = method === "thread/resume" && /^sample-codex-thread(-[0-9]+)?$/.test(params.threadId)
    assert.equal(params.approvalPolicy,"never")
    assert.equal(params.approvalsReviewer,"user")
    assert.equal(params.modelProvider,"openai")
    assert.equal(params.cwd,cwd)
    assert.equal(params.sandbox,"read-only")
    sandbox = {type:"readOnly",networkAccess:false}
    if (method === "thread/start") {
      assert.equal(params.allowProviderModelFallback,false)
      assert.deepEqual(params.environments, [])
    } else {
      assert.ok(params.threadId)
      assert.equal(params.excludeTurns, true)
    }
    if (params.dynamicTools) {
      assert.equal(method, "thread/start")
      assert.equal(params.ephemeral, true)
      assert.equal(params.isolatedDynamicTools, true)
      const offered = params.dynamicTools.map(tool => tool.name).sort()
      if (turns) assert.deepEqual(offered, names)
      names = offered
      const read = ["list_files", "read_file", "search_files"]
      assert.deepEqual(names, names.length === 3 ? read : [...read,"create_file","run_command","write_file"].sort())
    }
    if (params.threadId === "missing" || (resumed && missing)) {
      write({id,error:{code:-32602,message:"private provider error: unknown thread"}})
      continue
    }
    let fresh = "sample-codex-thread"
    for (let i = 1; chats.has(fresh); i++) fresh = "sample-codex-thread-" + i
    threadId = params.threadId === "wrong-resume" ? "wrong" : params.threadId ?? fresh
    model = params.model ?? "default"
    assert.ok(!chats.has(threadId), "a live chat must not be reopened")
    chats.set(threadId, model)
    ok({thread:{id:threadId},modelProvider:"openai",model, isolatedDynamicTools:names.length > 0,
        sandbox,cwd,approvalPolicy:params.approvalPolicy,approvalsReviewer:"user"})
  } else if (method === "thread/settings/update") {
    if (turns) {
      assert.ok(accountChecked && !names.length && chats.has(params.threadId))
      threadId = params.threadId
      model = chats.get(threadId)
      resumed = true
    }
    assert.equal(params.threadId,threadId)
    assert.deepEqual(params.environments, [])
    assert.deepEqual(params.sandboxPolicy, sandbox)
    assert.equal(params.approvalPolicy,"never")
    if (missing) {
      write({id,error:{code:-32602,message:"private provider error: unknown thread"}})
      continue
    }
    updated = true
    ok()
  } else if (method === "thread/read") {
    assert.equal(params.threadId,threadId)
    assert.equal(params.includeTurns,false)
    assert.equal(updated, resumed)
    verified = true
    ok({thread:{id:threadId,cwd,model,modelProvider:"openai",environments:[],ephemeral:names.length > 0}})
  } else if (method === "turn/start") {
    assert.ok(configured && accountChecked && verified)
    configured = accountChecked = verified = false
    turns++
    turnId = "native-turn-" + turns
    assert.equal(params.model ?? "default",model)
    assert.equal(params.threadId,threadId)
    assert.equal(params.cwd,cwd)
    assert.deepEqual(params.sandboxPolicy, sandbox)
    assert.equal(params.approvalPolicy,"never")
    assert.deepEqual(params.environments, [])
    assert.equal(params.input[0].type,"text")
    prompt = params.input[0].text.split("\n\nCurrent request:\n").at(-1)
    if (prompt.startsWith("inspect-inline")) {
      assert.equal(prompt, "inspect-inline\n\n[Text attachment: note.txt]\nsample")
      assert.equal(params.input.length, 3)
      for (const [part, mime] of [[params.input[1], "png"], [params.input[2], "jpeg"]]) {
        assert.deepEqual(Object.keys(part).sort(), ["type","url"])
        assert.equal(part.type, "image")
        assert.ok(part.url.startsWith("data:image/" + mime + ";base64,"))
        const bytes = Buffer.from(part.url.split(",")[1], "base64")
        assert.equal(bytes.toString("hex", 0, 2), mime === "png" ? "8950" : "ffd8")
      }
      prompt = "received text, PNG and JPEG"
    }
    if (prompt === "early") {
      assert.equal(params.effort,"high")
      notify("item/agentMessage/delta", {threadId,turnId:"old",itemId:"m",delta:"WRONG"})
      notify("turn/completed",{threadId,turn:{id:"old",status:"failed"}})
      notify("item/agentMessage/delta", {threadId:"wrong",turnId,itemId:"m",delta:"WRONG"})
      delta("🚀")
      reply("🚀")
    }
    ok({turn:{id:turnId,status:"inProgress",items:[]}})
    if (prompt === "early") continue
    if (prompt.startsWith("recover-")) {
      assert.equal(params.input.length, 1)
      await recovery(params.input[0].text)
      continue
    }
    if (prompt.startsWith("failure-")) {
      assert.equal(params.input.length, 1)
      await failureCase()
      continue
    }
    if (prompt === "lost-stream") {
      delta("kept before disconnect")
      process.stdout.write('{"method":"item/agentMessage/delta","params":{"delta":"private provider error', () => process.exit(2))
      continue
    }
    if (prompt === "crash") process.exit(2)
    if (prompt === "orphan") {
      // Stay alive even after the server's stdin writer disappears. Stop
      // independently after ten seconds if the supervisor fails its test.
      // Hold the only writer until the process actually exits.
      await waitFor("fixture-lease")
      openSync(home + "/fixture-lease", "w")
      setTimeout(() => process.exit(0), 10000)
      delta("waiting")
    }
    else if (prompt === "wait") delta("waiting")
    else if (prompt === "resume-check") reply(resumed ? "resumed" : "fresh")
    else if (prompt === "split") {
      delta("before local-synthetic-")
      delta("test-")
      reply("before local-synthetic-test-key after")
    }
    else if (prompt === "paired-command") project("run_command", {command:"printf 'sample tests passed'"})
    else if (prompt === "paired-history") {
      const previous = JSON.parse(params.input[0].text.split("\n")[1])
      assert.deepEqual(previous.turns, [[{role:"user",text:"paired-command"}, {role:"assistant",text:"accept"}]])
      reply("replayed")
    }
    else if (prompt === "paired-edit") project("read_file", {path:"fixture-lease"})
    else if (prompt === "entry-phases") {
      const note = {id:"m", type:"agentMessage", phase:"commentary"}
      notify("item/started", {...context(), item:{...note,text:""}})
      delta("Working")
      notify("item/completed", {...context(), item:{...note,text:"Working."}})
      const item = {id:"compact", type:"contextCompaction"}
      notify("item/started", {...context(),item})
      notify("item/completed", {...context(),item})
      notify("thread/compacted", context())
      notify("item/agentMessage/delta", {...context(), itemId:"reply",delta:"Done"})
      notify("item/completed", {...context(), item:{id:"reply",type:"agentMessage",text:"Done",phase:"final_answer"}})
      finish()
    }
    else if (prompt === "entry-private") project("read_file", {path:".env"})
    else if (prompt === "entry-search") project("search_files", {query:"needle"})
    else if (prompt === "entry-list") project("list_files", {path:""})
    else if (prompt === "suffix") { delta("part"); reply("partial") }
    else if (prompt === "error") finish("failed")
    else if (prompt === "interrupted") finish("interrupted")
    else if (prompt === "bad-terminal") notify("turn/completed",{threadId,turn:{status:"completed"}})
    else if (prompt === "tools") {
      const item = {type:"commandExecution",id:"tool",command:"make test",cwd,status:"inProgress"}
      notify("item/started",{...context(),item})
      notify("item/completed",{...context(),item:{...item,status:"completed",exitCode:0,aggregatedOutput:"sample tests passed"}})
      reply("done")
    } else if (prompt.startsWith("question")) question()
    else if (prompt === "ask" && names.includes("run_command")) project("run_command", {command:"node --version"})
    else if (prompt === "ask-file" && names.includes("create_file")) project("create_file", {path:"README.md",text:"sample\n"})
    else if (prompt === "read" && names.includes("read_file")) project("read_file", {path:"README.md"})
    else if (prompt === "forced-write") project("create_file", {path:"README.md",text:"sample\n"})
    else if (prompt === "forced-command") project("run_command", {command:"node --version"})
    else if (prompt === "secret-command") project("run_command", {command:"echo local-synthetic-test-key"})
    else if (prompt === "secret-read") project("read_file", {path:"sensitive.txt"})
    else if (prompt === "advertised") reply(JSON.stringify(names))
    else if (prompt.startsWith("ask")) request()
    else reply(prompt)
  } else if (method === "turn/steer") {
    assert.equal(prompt, "wait")
    assert.equal(params.threadId, threadId)
    assert.equal(params.expectedTurnId, turnId)
    assert.equal(params.input.length, 1)
    assert.equal(params.input[0].type, "text")
    const text = params.input[0].text
    if (text === "reject") { write({id, error:{code:-32602, message:"private provider error"}}); continue }
    if (text === "wrong-turn") { ok({turnId:"stale"}); continue }
    if (text === "wrong-thread") { ok({turnId,threadId:"other"}); continue }
    if (text === "wrong-request") { write({id:"unknown",result:{turnId}}); continue }
    if (text === "no-ack") continue
    ok({turnId})
    notify("item/completed", {...context(), item:{id:"m2", type:"agentMessage", text}})
    finish()
  } else if (!method && pending !== undefined) {
    assert.equal(id,pending)
    if (prompt.startsWith("question")) {
      if (prompt === "question") {
        assert.deepEqual(result, {answers:{"private-field":{answers:["Brief"]},notes:{answers:["Sample"]}}})
        plan("completed")
      } else assert.deepEqual(result, {answers:{}})
      notify("serverRequest/resolved",{threadId,requestId:pending})
      pending = undefined
      reply(prompt === "question" ? "before local-synthetic-test-key after" : "declined")
      continue
    }
    if (dynamic) {
      assert.equal(result.contentItems[0].type, "inputText")
      const text = result.contentItems[0].text
      assert.ok(!text.includes("local-synthetic-test-key"))
      if (prompt === "recover-write") {
        assert.equal(result.success, true)
        trace("committed")
        process.exit(2)
      }
      notify("item/completed", {...context(),item:{...dynamic,status:"completed"}})
      pending = undefined
      if (prompt === "paired-edit") {
        assert.equal(result.success, true)
        if (dynamic.tool === "read_file") {
          const {path, version} = JSON.parse(text)
          project("write_file", {path, version, text:""})
        } else delta("waiting")
        continue
      }
      reply(dynamic.tool === "read_file" ? text : (result.success ? "accept" : "decline"))
      continue
    }
    if (prompt === "ask-broad") assert.deepEqual(result,{permissions:{},scope:"turn"})
    else if (prompt === "ask-unknown") assert.equal(error.code,-32601)
    else if (["ask","ask-file"].includes(prompt)) assert.ok(["accept","decline"].includes(result.decision))
    else assert.deepEqual(result,{decision:"decline"})
    notify("serverRequest/resolved",{threadId,requestId:pending})
    pending = undefined
    reply(result?.decision ?? "decline")
  } else assert.fail("Unexpected client message")
}
