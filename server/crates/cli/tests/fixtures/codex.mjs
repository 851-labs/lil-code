#!/usr/bin/env node
// Scripted Codex v2 peer. No provider, configuration files or network.
import assert from "node:assert/strict"
import { appendFileSync, existsSync, openSync } from "node:fs"
import { createInterface } from "node:readline"

assert.equal(process.argv[2], "app-server")
assert.ok(process.argv.slice(3).includes('cli_auth_credentials_store="ephemeral"'))
for (const key of ["OPENAI_API_KEY", "CODEX_API_KEY", "LIL_CODE_TOKEN"]) {
  assert.equal(process.env[key], undefined)
}

const write = (frame) => process.stdout.write(JSON.stringify(frame) + "\n")
const notify = (method, params) => write({method, params})
let resumed = false, missing = false, threadId, cwd, sandbox, pending, prompt, authenticated = false
const turnId = "native-turn"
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
  const file = ["ask-file", "ask-root", "ask-outside", "ask-file-replaced", "ask-patch-updated"].includes(prompt)
  const changes = [{path: prompt === "ask-outside" ? "../escape" : "README.md",
                    kind:{type:"add"}, diff:"+sample\n"}]
  const item = file ?
    {id:"a", type:"fileChange", status:"inProgress", changes} :
    {id:"a", type:"commandExecution", status:"inProgress", cwd, command:"make test"}
  if (prompt !== "ask-missing-start") notify("item/started", {...context(), item})
  const params = {...context(), itemId:"a", reason:"Verify this task", startedAtMs:1}
  let method = file ? "item/fileChange/requestApproval" : "item/commandExecution/requestApproval"
  if (!file) Object.assign(params, {command:item.command, cwd, availableDecisions:["accept","decline"]})
  if (prompt === "ask-mismatch") params.command = "make changed"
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
  pending = prompt === "ask-file" ? 12 : "provider-ask"
  write({id:pending, method, params})
  if (prompt === "ask-replaced") {
    notify("item/started", {...context(),item:{...item,command:"make changed"}})
  }
  if (prompt === "ask-file-replaced") {
    notify("item/started", {...context(),item:{...item,changes:[{...changes[0],path:"other.md"}]}})
  }
  if (prompt === "ask-patch-updated") {
    notify("item/fileChange/patchUpdated",{...context(),itemId:"a",changes:[{...changes[0],diff:"+changed\n"}]})
  }
  if (prompt === "ask-resolved") {
    notify("serverRequest/resolved", {threadId,requestId:pending})
    pending = undefined
    reply("withdrawn")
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
    const item = {type:"commandExecution",id:"private-call",command:"local-synthetic-test-key",cwd,status:"inProgress"}
    notify("item/started",{...context(),item})
    for (const delta of ["local-synthetic-", "test-key"]) {
      notify("item/commandExecution/outputDelta",{...context(),itemId:item.id,delta})
    }
    notify("item/completed",{...context(),item:{...item,status:"completed",aggregatedOutput:"before local-synthetic-"}})
    delta("test-key after")
  }
  pending = "private-request"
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
  if (missing && ["thread/start", "thread/resume", "turn/start"].includes(method)) {
    appendFileSync(process.env.HOME + "/resume-attempts", method + "\n")
  }
  if (method === "initialize") {
    assert.equal(params.capabilities.experimentalApi,true)
    ok({userAgent:"test"})
  } else if (method === "initialized") {
    assert.equal(id,undefined)
  } else if (method === "config/read") {
    cwd = params.cwd
    missing = existsSync(cwd + "/missing-session")
    ok({config:{cli_auth_credentials_store:"ephemeral"}})
  } else if (method === "account/login/start") {
    assert.equal(params.type,"apiKey")
    assert.ok(params.apiKey.length > 0)
    if (params.apiKey === "expired-local-synthetic-test-key") {
      // The queue test removes this gate only once the next prompt is durable.
      while (existsSync(cwd + "/hold-login")) await new Promise(resolve => setTimeout(resolve, 10))
      notify("account/login/completed", {loginId:null, success:false, error:"private provider error"})
      ok({type:"apiKey"})
      continue
    }
    if (params.apiKey === "local-invalid-test-key") {
      write({id,error:{code:-32000,message:"private provider error"}})
      continue
    }
    authenticated = true
    ok({type:"apiKey"})
    notify("account/login/completed",{loginId:null, success:true,error:null})
  } else if (method === "thread/start" || method === "thread/resume") {
    assert.ok(authenticated)
    resumed = method === "thread/resume" && params.threadId === "sample-codex-thread"
    assert.equal(params.approvalPolicy,"on-request")
    assert.equal(params.approvalsReviewer,"user")
    assert.equal(params.modelProvider,"openai")
    assert.equal(params.cwd,cwd)
    assert.ok(["workspace-write","read-only"].includes(params.sandbox))
    sandbox = {type:params.sandbox==="workspace-write"?"workspaceWrite":"readOnly",networkAccess:false}
    if (method === "thread/start") assert.equal(params.allowProviderModelFallback,false)
    else assert.ok(params.threadId)
    if (params.threadId === "missing" || (resumed && missing)) {
      write({id,error:{code:-32602,message:"private provider error: unknown thread"}})
      continue
    }
    threadId = params.threadId === "wrong-resume" ? "wrong" : params.threadId ?? "sample-codex-thread"
    ok({thread:{id:threadId},modelProvider:"openai",model:params.model??"default",
        sandbox,cwd,approvalPolicy:params.approvalPolicy,approvalsReviewer:"user"})
  } else if (method === "turn/start") {
    assert.equal(params.threadId,threadId)
    assert.equal(params.cwd,cwd)
    assert.equal(params.sandboxPolicy.type,sandbox.type)
    assert.equal(params.sandboxPolicy.networkAccess,false)
    if (sandbox.type === "workspaceWrite") assert.deepEqual(params.sandboxPolicy.writableRoots,[cwd])
    assert.equal(params.input[0].type,"text")
    prompt = params.input[0].text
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
      openSync("fixture-lease", "w")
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
      reply(prompt === "question" ? "test-key after" : "declined")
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
