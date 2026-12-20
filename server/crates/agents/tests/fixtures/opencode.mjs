#!/usr/bin/env node
// A local ACP v1 peer for the Rust supervisor. It performs no model or tool calls.
import { strict as assert } from 'node:assert'
import { existsSync } from 'node:fs'
import { createInterface } from 'node:readline'
import { setTimeout as delay } from 'node:timers/promises'

assert.deepEqual(process.argv.slice(2), ['acp'])
assert.equal(process.env.OPENCODE_DISABLE_PROJECT_CONFIG, '1')
assert.equal(process.env.OPENCODE_DISABLE_CLAUDE_CODE, '1')
assert.equal(process.env.LIL_CODE_TOKEN, undefined)
assert.ok(process.env.OPENAI_API_KEY === 'local-synthetic-test-key')
const policy = JSON.parse(process.env.OPENCODE_CONFIG_CONTENT)
assert.equal(policy.agents.title.disabled, true)
assert.equal(policy.automations, false)
assert.equal(policy.snapshots, false)
const rules = Object.fromEntries(policy.permissions.map(rule => [rule.action, rule.effect]))
assert.equal(rules['*'], 'deny')
assert.equal(rules.external_directory, 'deny')
assert.equal(rules.glob, rules.read)
assert.equal(rules.grep, rules.read)
assert.equal(rules.shell, rules.edit)
assert.ok(['ask', 'deny'].includes(rules.edit))
const write = frame => process.stdout.write(JSON.stringify({jsonrpc: '2.0', ...frame}) + '\n')
const sessionId = 'ses_fixture'
const update = (sessionUpdate, data, source = sessionId) => write({
  method: 'session/update',
  params: {sessionId: source, update: {sessionUpdate, ...data}},
})
const say = (text, source) => update('agent_message_chunk', {content: {type: 'text', text}}, source)
const partial = () => {
  say('partial')
  // A failed or interrupted prompt must not flush a possible credential prefix.
  say('local-synthetic-')
}
const settings = currentValue => ({
  configOptions: [{
    id: 'model', type: 'select', category: 'model', name: 'Model', currentValue,
    options: ['openai/default', 'openai/test'].map(value => ({name: value, value})),
  }],
})
const tool = {
  toolCallId: 'call_1', kind: 'execute', name: 'bash', title: 'Run make test',
  status: 'pending', locations: [{path: process.cwd()}],
  rawInput: {command: 'make test', cwd: process.cwd()},
}
let promptId, input, attached = false, initialized = false, resumed = false
const finish = (stopReason = 'end_turn') => write({id: promptId, result: {stopReason}})
for await (const line of createInterface({input: process.stdin})) {
  const {jsonrpc, method, id, params, result, error} = JSON.parse(line)
  assert.equal(jsonrpc, '2.0')
  const reply = result => write({id, result})
  const fail = (code, data) => write({id, error: {code, message: 'private provider error', data}})
  const sessionError = (errorName, status) => {
    partial()
    fail(-32603, {service: 'session', errorName, status, retryAfterMs: 60000})
  }
  if (method === 'initialize') {
    assert.equal(params.protocolVersion, 1)
    assert.deepEqual(params.clientCapabilities, {})
    initialized = true
    reply({
      protocolVersion: 1,
      agentInfo: {name: 'OpenCode test', version: '1'},
      agentCapabilities: {loadSession: true, sessionCapabilities: {resume: {}}},
    })
    continue
  }
  assert(initialized)
  if (method === 'session/new' || method === 'session/resume') {
    assert.equal(params.cwd, process.cwd())
    assert.deepEqual(params.mcpServers, [])
    if (method === 'session/resume' && (params.sessionId !== sessionId || existsSync('fixture-expired'))) {
      fail(-32602)
      continue
    }
    attached = true
    resumed = method === 'session/resume'
    // Neither a late replay before setup nor another session's chunks are live.
    say('old transcript')
    reply({...settings('openai/default'), ...(method === 'session/new' && {sessionId})})
    continue
  }
  assert(attached)
  if (method === 'session/set_config_option') {
    assert.deepEqual(params, {sessionId, configId: 'model', value: 'openai/test'})
    reply(settings(params.value))
    continue
  }
  if (method === 'session/cancel') {
    assert.equal(params.sessionId, sessionId)
    finish('cancelled')
    continue
  }
  if (!method) {
    assert.equal(id, 0)
    if (input === 'unsupported') {
      assert.equal(error.code, -32601)
      say('unsupported')
    } else if (['withdrawn', 'permanent', 'stale', 'amended', 'terminal'].includes(input)) {
      assert.deepEqual(result, {outcome: {outcome: 'cancelled'}})
      say('denied')
    } else {
      const outcome = result.outcome
      assert(!outcome.optionId || ['once', 'reject'].includes(outcome.optionId))
      say(outcome.optionId === 'once' ? 'approved' : 'denied')
    }
    finish()
    continue
  }
  assert.equal(method, 'session/prompt')
  assert.equal(params.sessionId, sessionId)
  assert.equal(params.prompt[0].type, 'text')
  promptId = id
  input = params.prompt[0].text
  say('wrong session', 'ses_unrelated')
  switch (input) {
    case 'access':
      say([rules.read, rules.edit, existsSync('private.txt') ? 'project' : 'empty'].join('/'))
      finish()
      break
    case 'split':
      say('before local-synthetic-')
      say('test-')
      say('key after')
      finish()
      break
    case 'resume-check': say(resumed ? 'resumed' : 'fresh'); finish(); break
    case 'wait': say('waiting'); break
    case 'crash': process.exit(42)
    case 'malformed': process.stdout.write('{"id":1}\n'); break
    case 'error': fail(-32000); break
    case 'partial-rate': sessionError('provider.rate-limit', 429); break
    case 'partial-quota': sessionError('provider.quota', 429); break
    case 'partial-timeout': sessionError('provider.timeout', 504); break
    case 'partial-unknown': sessionError('provider.transport', 429); break
    case 'partial-auth': partial(); fail(-32000); break
    case 'partial-cancelled': partial(); finish('cancelled'); break
    case 'partial-request-cancelled': partial(); fail(-32800); break
    case 'limited': partial(); finish('max_tokens'); break
    case 'cancelled': finish('cancelled'); break
    case 'unsupported':
      write({id: 0, method: 'terminal/create', params: {sessionId}})
      break
    case 'approve':
    case 'amended':
    case 'terminal':
    case 'withdrawn':
    case 'stale':
    case 'permanent': {
      const options = [
        {kind: 'allow_always', optionId: 'always', name: 'Always allow'},
        {kind: 'reject_once', optionId: 'reject', name: 'Reject'},
      ]
      if (input !== 'permanent') options.push({kind: 'allow_once', optionId: 'once', name: 'Allow once'})
      write({
        id: 0, method: 'session/request_permission',
        params: {sessionId: input === 'stale' ? 'other' : sessionId, toolCall: tool, options},
      })
      if (input === 'withdrawn') write({method: '$/cancel_request', params: {requestId: 0}})
      if (input === 'amended' || input === 'terminal') {
        // Give the server a chance to display the original approval.
        await delay(25)
        update('tool_call_update', {
          toolCallId: tool.toolCallId,
          ...(input === 'terminal'
            ? {status: 'completed'}
            : {rawInput: {...tool.rawInput, command: 'make something-else'}}),
        })
      }
      break
    }
    case 'activity': {
      const toolCallId = 'private-call'
      update('plan', {entries:[{content:'Check sample',priority:'medium',status:'in_progress'}]})
      update('tool_call', {...tool,toolCallId,title:'local-synthetic-test-key'})
      for (const text of ['before local-synthetic-', 'test-key after']) {
        update('tool_call_update', {toolCallId,status:'in_progress',title:'private-title',
          content:[{type:'content',content:{type:'text',text}}]})
      }
      update('tool_call_update',{toolCallId,status:'completed',rawOutput:{private:'local-synthetic-test-key'}})
      update('plan', {entries:[{content:'Check sample',priority:'medium',status:'completed'}]})
      say('done')
      finish()
      break
    }
    case 'tools':
      update('tool_call', tool)
      update('tool_call_update', {
        toolCallId: tool.toolCallId, status: 'completed',
        content: [{type: 'content', content: {type: 'text', text: 'test output'}}],
      })
      say('done')
      finish()
      break
    default:
      say('echo: ')
      say(input)
      finish()
  }
}
