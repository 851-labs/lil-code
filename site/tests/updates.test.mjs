import assert from 'node:assert/strict'
import { test } from 'node:test'
import { imageName, imagePath, previewPrefix } from '../src/releases.ts'
import { previewWorker } from '../src/updates.ts'

const base = 'https://docs.invalid'
const feed = previewPrefix + 'appcast.xml'
const bytes = new Uint8Array([0, 10, 13, 128, 255])
const release = { version: '0.2.0', build: 42, size: bytes.length, sha256: 'a'.repeat(64) }
const download = imagePath(release)
const worker = previewWorker([release], { build: 42, size: bytes.length, sha256: 'b'.repeat(64) })
const noLookup = () => assert.fail('Unexpected asset or network lookup')
const serve = (path, fetch = noLookup, method = 'GET', handler = worker) =>
  handler.fetch(new Request(base + path, { method, headers: {
    Cookie: 'test', Range: 'bytes=0-2', 'If-None-Match': '*',
  } }), { ASSETS: { fetch } })

async function empty(response, status) {
  assert.equal(response.status, status)
  assert.equal(response.headers.get('Cache-Control'), 'no-store')
  assert.equal(response.headers.get('Location'), null)
  assert.equal(await response.text(), '')
}

test('unregistered objects and invalid methods never reach the docs shell or redirect', async () => {
  const closed = previewWorker([], null)
  for (const method of ['GET', 'HEAD']) {
    for (const path of [feed, feed + '?check=1', download]) {
      await empty(await serve(path, noLookup, method, closed), 404)
    }
    for (const path of [
      previewPrefix, previewPrefix + 'downloads/', previewPrefix + 'candidate.xml',
      download.replace('0.2.0', '1.2.0'), download.replace('aaaa', 'bbbb'),
      download + '/extra', download.replace('arm64', 'x86'), download.replace('.dmg', '%2edmg'),
    ]) await empty(await serve(path, noLookup, method), 404)
  }
  await empty(await serve(feed, noLookup, 'POST'), 404)
  await empty(await serve(download, noLookup, 'PATCH'), 404)
  assert.equal(await (await serve('/what-syncs', () => new Response('Docs'))).text(), 'Docs')
})

test('a registered image can be verified before a feed exists', async () => {
  const imageOnly = previewWorker([release], null)
  await empty(await serve(feed, noLookup, 'GET', imageOnly), 404)
  const response = await serve(download, () => new Response(bytes), 'GET', imageOnly)
  assert.deepEqual(new Uint8Array(await response.arrayBuffer()), bytes)
})

test('a registered asset failure cannot authorize a first release or become cacheable', async () => {
  for (const path of [download, feed]) {
    for (const status of [200, 302, 403, 404, 500]) {
      await empty(await serve(path, () => new Response('Error', {
        status, headers: { 'Content-Type': 'text/html', Location: 'https://invalid.example' },
      })), 502)
    }
    await empty(await serve(path, () => { throw new Error('offline') }), 502)
    await empty(await serve(path, () => new Response(bytes, { headers: { 'Content-Encoding': 'gzip' } })), 502)
  }
  await empty(await serve(download, () => new Response(bytes, { headers: { 'Content-Length': '6' } })), 502)
})

test('GET and HEAD return exact published objects and ignore incoming range and cache headers', async () => {
  for (const [path, type, cache] of [
    [feed, 'application/xml', 'no-cache, no-transform'],
    [download, 'application/octet-stream', 'public, max-age=31536000, immutable, no-transform'],
  ]) {
    for (const method of ['GET', 'HEAD']) {
      const response = await serve(path + '?check=1', (url, init) => {
        assert.equal(url, base + path)
        assert.equal(init.method, method)
        assert.equal(init.redirect, 'manual')
        assert.deepEqual(init.headers, { 'Accept-Encoding': 'identity' })
        return method === 'HEAD' ? new Response(null) : new Response(bytes)
      }, method)
      assert.equal(response.status, 200)
      assert.equal(response.headers.get('Content-Type'), type)
      assert.equal(response.headers.get('Content-Encoding'), 'identity')
      assert.equal(response.headers.get('Content-Length'), String(bytes.length))
      assert.equal(response.headers.get('Cache-Control'), cache)
      assert.equal(response.headers.get('X-Content-Type-Options'), 'nosniff')
      assert.equal(response.headers.get('Content-Disposition'),
        path === feed ? null : `attachment; filename="${imageName(release)}"`)
      assert.equal(response.headers.get('Location'), null)
      assert.deepEqual(new Uint8Array(await response.arrayBuffer()), method === 'HEAD' ? new Uint8Array() : bytes)
    }
  }
})
