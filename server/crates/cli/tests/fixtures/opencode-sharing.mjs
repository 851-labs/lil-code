#!/usr/bin/env node
// Offline ACP v1 peer. Its four-session barrier can only be satisfied by
// distinct native conversations on a single, simultaneously active pipe.
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { appendFileSync, existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { createInterface } from 'node:readline'

assert.deepEqual(process.argv.slice(2), ['acp'])
assert.equal(process.env.LIL_CODE_TOKEN, undefined)
for (const name of ['PROJECT_CONFIG', 'CLAUDE_CODE', 'AUTOUPDATE', 'MODELS_FETCH']) {
  assert.equal(process.env['OPENCODE_DISABLE_' + name], '1')
}
const config = JSON.parse(process.env.OPENCODE_CONFIG_CONTENT)
assert.ok(config.agents.title.disabled && !config.automations && !config.snapshots)
for (const rule of config.permissions) assert.equal(rule.effect, 'deny')
assert.ok(config.permissions.some(rule => rule.action === '*' && rule.resource === '*'))
assert.deepEqual(readdirSync(process.cwd()), [])

const worker = randomUUID()
const home = process.env.HOME
const loadOnly = existsSync(home + '/load-only')
const sessions = new Map(), held = new Map(), requests = new Set(), callbacks = new Map()
let initialized = false

const send = frame => process.stdout.write(JSON.stringify({jsonrpc:'2.0', ...frame}) + '\n')
const say = (sessionId, text) => send({
  method:'session/update',
  params:{sessionId,update:{sessionUpdate:'agent_message_chunk',content:{type:'text',text}}}
})
const done = (t, stopReason='end_turn') => send({id:t.id,result:{sessionId:t.sessionId,stopReason}})
const choices = currentValue => ({
  configOptions:[{id:'model',category:'model',type:'select',name:'Model',currentValue,
    options:['openai/default','openai/test','openai/other'].map(value => ({name:value,value}))}]
})

// Attempt permission, filesystem and terminal calls from every live chat.
// No host operation is ever executed by this peer.
function tools(t) {
  const sessionId = t.sessionId
  const ask = (method,params) => {
    const id = randomUUID()
    callbacks.set(id,method)
    send({id,method,params:{sessionId,...params}})
  }
  const options = [
    {kind:'allow_once',optionId:'once',name:'Allow once'},
    {kind:'reject_once',optionId:'reject',name:'Reject'}
  ]
  const cwd = process.cwd()
  const path = cwd + '/sample.txt'
  for (const tool of [
    {kind:'execute',name:'shell',locations:[{path:cwd}],rawInput:{cwd,command:'make test'}},
    {kind:'edit',name:'write',locations:[{path}],rawInput:{path,content:'blocked'},
      content:[{type:'diff',path,oldText:null,newText:'blocked'}]}
  ]) {
    ask('session/request_permission', {options,toolCall:{
      ...tool,toolCallId:randomUUID(),title:'Attempt a project action',status:'pending'
    }})
  }
  ask('fs/read_text_file',{path})
  ask('fs/write_text_file',{path,content:'blocked'})
  ask('terminal/create',{command:'make',args:['test'],cwd})
  for (const method of ['output','wait_for_exit','kill','release']) {
    ask('terminal/'+method,{terminalId:'unknown'})
  }
}

function release() {
  const group = [...held.values()]
  held.clear()
  assert.equal(group.length,4)
  for (const t of group) {
    assert.equal(t.phase,group[0].phase)
    say(t.sessionId,t.phase + ' ')
  }
  for (const t of group.reverse()) say(t.sessionId,t.label + ' ')
  for (const t of group) say(t.sessionId,worker)
  if (group[0].phase === 'crash') {
    // The replacement has loadSession only. A clean restart advertises
    // session/resume to exercise the two negotiated recovery methods.
    writeFileSync(home + '/load-only','')
    process.stdout.end(() => process.exit(2))
    return
  }
  for (const t of group) done(t)
}

function prompt(t) {
  if (t.phase === 'probe' || t.phase === 'continue') {
    say(t.sessionId,t.text)
    done(t)
    return
  }
  assert.ok(!held.has(t.label))
  held.set(t.label,t)
  if (t.phase === 'pause') {
    if (held.size === 2) {
      for (const item of held.values()) say(item.sessionId,item.text)
    }
  } else if (held.size === 4) {
    if (t.phase === 'tools') {
      for (const item of held.values()) tools(item)
    } else release()
  }
}

for await (const line of createInterface({input:process.stdin})) {
  const {jsonrpc,method,id,params:p,result,error} = JSON.parse(line)
  assert.equal(jsonrpc,'2.0')
  if (!method) {
    assert.ok(callbacks.has(id))
    if (callbacks.get(id) === 'session/request_permission') {
      assert.deepEqual(result,{outcome:{outcome:'cancelled'}})
    } else assert.equal(error.code,-32601)
    callbacks.delete(id)
    if (!callbacks.size) {
      assert.deepEqual(readdirSync(process.cwd()),[])
      release()
    }
    continue
  }
  if (method === 'session/cancel') {
    assert.equal(id,undefined)
    assert.deepEqual(p,{sessionId:held.get('alpha').sessionId})
    done(held.get('alpha'),'cancelled')
    say(p.sessionId,'WRONG after cancellation')
    done(held.get('beta'))
    held.clear()
    continue
  }
  assert.ok(Number.isSafeInteger(id) && !requests.has(id), 'RPC IDs must be unique across chats')
  requests.add(id)
  const reply = result => send({id,result})
  if (method === 'initialize') {
    assert.ok(!initialized)
    initialized = true
    assert.equal(p.protocolVersion,1)
    assert.deepEqual(p.clientCapabilities,{})
    const agentCapabilities = {loadSession:true}
    if (!loadOnly) agentCapabilities.sessionCapabilities = {resume:{}}
    reply({protocolVersion:1,agentCapabilities})
    continue
  }
  assert.ok(initialized)
  if (['session/new','session/load','session/resume'].includes(method)) {
    assert.equal(p.cwd,process.cwd())
    assert.deepEqual(p.mcpServers,[])
    const fresh = method === 'session/new'
    if (!fresh) assert.equal(method,loadOnly ? 'session/load' : 'session/resume')
    const sessionId = fresh ? 'ses_sharing_' + randomUUID() : p.sessionId
    assert.match(sessionId,/^ses_sharing_[0-9a-f-]{36}$/)
    assert.ok(!sessions.has(sessionId))
    const path = home + '/' + sessionId
    if (fresh) writeFileSync(path,'',{flag:'wx'})
    else assert.ok(readFileSync(path,'utf8').length > 0)
    sessions.set(sessionId,{path,fresh,model:'openai/default'})
    // Pre-prompt history is never output for another live prompt.
    say(sessionId,'WRONG replay')
    reply({...choices('openai/default'),...(fresh && {sessionId})})
    continue
  }
  const chat = sessions.get(p.sessionId)
  assert.ok(chat)
  if (method === 'session/set_config_option') {
    assert.equal(p.configId,'model')
    assert.equal(chat.model,'openai/default')
    chat.model = p.value
    reply(choices(chat.model))
    continue
  }
  assert.equal(method,'session/prompt')
  assert.equal(p.prompt.length,1)
  assert.equal(p.prompt[0].type,'text')
  const input = p.prompt[0].text
  assert.match(input,/^(seed|hot|cold|crash|pause|continue|probe|tools) [a-z]+$/)
  const [phase,label] = input.split(' ')
  const expectedKey = label === 'key' ? 'offline-rotated-fixture' : 'offline-sharing-fixture'
  assert.ok(process.env.OPENAI_API_KEY === expectedKey)
  assert.equal(chat.model,label === 'model' ? 'openai/other' : 'openai/test')
  // The private transcript is indexed by native session ID, never by the
  // HTTP prompt. Crossed resume IDs, fallback to new, or replay all fail.
  appendFileSync(chat.path,input + '\n')
  const history = readFileSync(chat.path,'utf8').trimEnd().split('\n')
  const prior = {
    hot:['seed'], crash:['seed'], cold:['seed',loadOnly ? 'crash' : 'hot'], continue:['pause']
  }
  assert.deepEqual(history,[...(prior[phase] ?? []),phase].map(stage => stage + ' ' + label))
  if (phase === 'cold') assert.ok(!chat.fresh)
  say('ses_unbound','WRONG session')
  prompt({id,phase,label,sessionId:p.sessionId,text:input+' '+worker})
}
