import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { checkManifest, stageUpdates } from '../scripts/stage-updates.mjs'
import { imagePath, macReleases, previewPrefix, signedFeed } from '../src/releases.ts'

const digest = bytes => createHash('sha256').update(bytes).digest('hex')
const bytes = Buffer.from([0, 255, 10, 13, 9])
const image = { version: '0.2.0', build: 42, size: bytes.length, sha256: digest(bytes) }
const xml = Buffer.from(`<sparkle:version>42</sparkle:version>
<enclosure url="https://code.lil.tech${imagePath(image)}" length="${bytes.length}"/>
<!-- sparkle-signatures:
fixture only
-->
`)
const feed = { build: 42, size: xml.length, sha256: digest(xml) }
const local = { releases: [image], feed: null, get: async () => new Response(bytes) }
const cdn = 'https://release-assets.githubusercontent.com/github-production-release-asset/1501584152/a1b2-ccc'
const redirect = target => Response.redirect(target, 302)

test('the first public Mac preview keeps its original download address', () => {
  const first = macReleases.find(release => release.build === 8)
  assert.ok(first)
  assert.equal(first.size, 18_232_924)
  assert.equal(imagePath(first), '/updates/macos/preview/downloads/'
    + '33077edd698892ebca8e89edacbff171806e64b3eaa251b7760b628cbacfff04/Lil-Code-0.1.0-8-arm64.dmg')
})

test('Lil Code 0.2.0 keeps its download address and the exact bytes of its signed feed', async () => {
  assert.equal(imagePath(macReleases.find(release => release.build === 9)), '/updates/macos/preview/downloads/'
    + '2c799333da55c2e58eee787edd774586b08deae9f617a956abdd60ea9f615e13/Lil-Code-0.2.0-9-arm64.dmg')
  const feed = await readFile(new URL('../release/appcast.xml', import.meta.url))
  assert.equal(feed.length, signedFeed.size)
  assert.equal(digest(feed), signedFeed.sha256)
})

async function workspace(t) {
  const root = await mkdtemp(join(tmpdir(), 'docs-update-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  await mkdir(join(root, 'dist'))
  return root
}

test('the manifest is bounded and the empty configuration performs no network or file writes', async t => {
  checkManifest(macReleases, signedFeed)
  const root = await workspace(t)
  await stageUpdates(root, { releases: [], feed: null, get: () => assert.fail('Unexpected network') })
  assert.deepEqual(await readdir(join(root, 'dist')), [])
  for (const patch of [
    { version: '../../elsewhere' }, { version: '1.0.0?url=other' }, { build: 0 },
    { size: 0 }, { size: 25 * 1024 * 1024 + 1 }, { sha256: '0' }, { sha256: 'A'.repeat(64) },
  ]) assert.throws(() => checkManifest([{ ...image, ...patch }], null))
  assert.throws(() => checkManifest([image, image], null))
  assert.throws(() => checkManifest([], feed))
  assert.throws(() => checkManifest([image], { ...feed, size: 65537 }))
})

test('only the exact GitHub asset may redirect once to its repository CDN', async t => {
  const root = await workspace(t)
  const requests = []
  await stageUpdates(root, { ...local, get: async (url, init) => {
    requests.push(url)
    assert.equal(init.redirect, 'manual')
    assert.equal(init.credentials, 'omit')
    assert.equal(init.cache, 'no-store')
    assert.deepEqual(init.headers, { 'Accept-Encoding': 'identity', Accept: 'application/octet-stream' })
    return requests.length === 1 ? redirect(cdn) : new Response(bytes)
  } })
  assert.deepEqual(requests, [
    'https://github.com/851-labs/miso/releases/download/v0.2.0/Miso-0.2.0-42-arm64.dmg', cdn,
  ])
  assert.deepEqual(await readFile(join(root, 'dist', imagePath(image))), bytes)
  await assert.rejects(readFile(join(root, 'dist', previewPrefix, 'appcast.xml')), { code: 'ENOENT' })
  for (const target of [
    'https://invalid.example/path', cdn.replace('https:', 'http:'), cdn.replace('1501584152', '1'),
    cdn.replace('https://', 'https://user@'), cdn.replace('.com/', '.com.invalid/'),
  ]) {
    let calls = 0
    await assert.rejects(stageUpdates(root, { ...local, get: async () => { calls++; return redirect(target) } }))
    assert.equal(calls, 1)
  }
})

test('upstream errors, truncation, excess data or mismatched bytes stop deployment', async t => {
  const root = await workspace(t)
  for (const get of [
    () => redirect(cdn), () => new Response(bytes, { status: 404 }),
    () => new Response(bytes, { headers: { 'Content-Encoding': 'gzip' } }),
    () => new Response(bytes, { headers: { 'Content-Length': '100' } }),
    () => new Response(bytes.subarray(1)), () => new Response(Buffer.concat([bytes, bytes])),
    () => new Response(Buffer.alloc(bytes.length)), () => { throw new Error('network') },
  ]) {
    await assert.rejects(stageUpdates(root, { ...local, get }), /Deployment stopped/)
    assert.deepEqual(await readdir(join(root, 'dist')), [])
  }
})

test('a later build preserves earlier images and the original signed feed bytes', async t => {
  const root = await workspace(t)
  const appcast = join(root, 'release', 'appcast.xml')
  const served = join(root, 'dist', previewPrefix, 'appcast.xml')
  await mkdir(join(root, 'release'))
  await writeFile(appcast, xml)
  await stageUpdates(root, { ...local, feed })
  const next = Buffer.from([1, 2, 3])
  const second = { version: '0.2.1', build: 43, size: next.length, sha256: digest(next) }
  const both = { releases: [image, second], feed, get: async url =>
    new Response(url.includes('/v0.2.1/') ? next : bytes) }
  await stageUpdates(root, both)
  assert.deepEqual(await readFile(join(root, 'dist', imagePath(image))), bytes)
  assert.deepEqual(await readFile(join(root, 'dist', imagePath(second))), next)
  assert.deepEqual(await readFile(served), xml)
  await assert.rejects(stageUpdates(root, { ...both, feed: { ...feed, build: 43 } }), /appcast mismatch/)
  await writeFile(appcast, Buffer.alloc(xml.length))
  await assert.rejects(stageUpdates(root, both), /appcast mismatch/)
  assert.deepEqual(await readFile(served), xml)
  assert.deepEqual(await readFile(join(root, 'dist', imagePath(image))), bytes)
})
