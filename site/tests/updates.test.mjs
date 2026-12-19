import assert from 'node:assert/strict'
import { test } from 'node:test'
import worker from '../src/updates.ts'

const base = 'https://docs.invalid/updates/macos/preview/'
const download = 'downloads/' + 'a'.repeat(64) + '/Lil-Code-0.1.0-5-arm64.dmg'
const shell = () => new Response('Docs', { headers: { 'Content-Type': 'text/html; charset=utf-8' } })
const serve = (file, fetch, method = 'GET') =>
  worker.fetch(new Request(new URL(file, base), { method }), { ASSETS: { fetch } })

test('missing Mac updates never return the docs shell or redirect', async () => {
  for (const file of ['appcast.xml', download, 'downloads/', 'appcast.xml?check=1']) {
    for (const method of ['GET', 'HEAD']) {
      const response = await serve(file, shell, method)
      assert.equal(response.status, 404)
      assert.equal(response.headers.get('Cache-Control'), 'no-store')
      assert.equal(response.headers.get('Location'), null)
      assert.equal(await response.text(), '')
    }
  }
  for (const file of ['candidate.xml', 'downloads/Lil-Code-Handoff.dmg', download.replace('/aa', '/x')]) {
    assert.equal((await serve(file, () => assert.fail('Unexpected object lookup'))).status, 404)
  }
  const guide = await serve('/what-syncs', shell)
  assert.equal(await guide.text(), 'Docs')
})

test('an upstream error cannot authorize a first release', async () => {
  for (const status of [302, 403, 500]) {
    const response = await serve('appcast.xml', () => new Response('Error', {
      status, headers: { 'Content-Type': 'text/html' },
    }))
    assert.equal(response.status, 502)
  }
  const encoded = await serve('appcast.xml', () => new Response(null, { headers: { 'Content-Encoding': 'gzip' } }))
  assert.equal(encoded.status, 502)
})

test('the feed revalidates and content-addressed images keep the original bytes', async () => {
  const bytes = new Uint8Array([0, 10, 13, 128, 255])
  for (const [file, type, cache] of [
    ['appcast.xml', 'application/xml', 'no-cache, no-transform'],
    [download, 'application/octet-stream', 'public, max-age=31536000, immutable, no-transform'],
  ]) {
    const response = await serve(file, (url, init) => {
      assert.equal(url, base + file)
      assert.equal(init.redirect, 'manual')
      assert.equal(init.headers['Accept-Encoding'], 'identity')
      return new Response(bytes)
    })
    assert.equal(response.status, 200)
    assert.equal(response.headers.get('Content-Type'), type)
    assert.equal(response.headers.get('Content-Encoding'), 'identity')
    assert.equal(response.headers.get('Cache-Control'), cache)
    assert.deepEqual(new Uint8Array(await response.arrayBuffer()), bytes)
  }
})
