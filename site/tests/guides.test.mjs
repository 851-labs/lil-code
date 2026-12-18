import assert from 'node:assert/strict'
import { test } from 'node:test'
import { guides } from '../src/guides.ts'
import { clientSource, examples } from '../src/examples.ts'

test('routes, sections and guide links resolve uniquely', () => {
  const paths = new Set(guides.map(guide => guide.path))
  assert.equal(paths.size, guides.length)
  assert.ok(paths.has('/'))
  for (const guide of guides) {
    const ids = new Set()
    for (const { id, blocks } of guide.sections) {
      assert.match(id, /^[a-z][a-z-]*$/)
      assert.ok(!ids.has(id), 'Duplicate section ' + id)
      ids.add(id)
      for (const block of blocks) {
        if (typeof block !== 'string') continue
        for (const [, target] of block.matchAll(/\]\(([^)]+)\)/g)) {
          assert.ok(paths.has(target), 'Missing guide ' + target)
        }
      }
    }
  }
})

test('the sync overview distinguishes portable credentials and local state', () => {
  const sync = guides.find(guide => guide.path === '/what-syncs')
  const [table] = sync.sections[0].blocks
  assert.equal(table.rows.length, 9)
  assert.deepEqual(table.rows.filter(([, behavior]) => behavior !== 'Synced'), [
    ['Accounts and supported credentials', 'Synced, encrypted'],
    ['Local checkout paths', 'Machine-specific'],
    ['Running processes and terminals', 'Machine-specific'],
    ['Device identity keys', 'Machine-specific'],
  ])
})

test('CLI calls have valid JSON and each mutation has its own request ID', () => {
  const requests = new Set()
  for (const { code, language } of Object.values(examples)) {
    if (language !== 'Shell') continue
    for (const [, method, json] of code.matchAll(/lil-code api call ([\w.]+) '([^']+)'/g)) {
      const params = JSON.parse(json)
      if (!/\.(register|start|respond|issue|revoke)$/.test(method)) continue
      assert.ok(params.requestId && !requests.has(params.requestId), method)
      requests.add(params.requestId)
    }
  }
  assert.ok(requests.size > 0)
})

test('wire examples have the correct content length and SSE frame boundaries', () => {
  const [headers, body] = examples.describe.code.split('\n\n')
  assert.ok(headers.includes('Content-Length: ' + Buffer.byteLength(body)))
  assert.equal(JSON.parse(body).method, 'project.list')
  assert.ok(examples.events.code.endsWith('\n\n'))
  for (const frame of examples.events.code.trim().split('\n\n')) {
    const [event, data] = frame.split('\n')
    assert.match(event, /^event: (ready|changed)$/)
    JSON.parse(data.replace(/^data: /, ''))
  }
})

test('the downloadable client follows the same steps as the article', () => {
  assert.equal(examples.readClient.code.replace(/refresh\(\)$/, examples.watchClient.code) + '\n', clientSource)
})
