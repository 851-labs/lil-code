import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { imageName, imagePath, macReleases, previewPrefix, signedFeed } from '../src/releases.ts'

const maxFile = 25 * 1024 * 1024 // Workers static asset limit
const digest = bytes => createHash('sha256').update(bytes).digest('hex')
const validDigest = value => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value)

export function checkManifest(releases, feed) {
  const versions = new Set()
  let last = 0
  for (const release of releases) {
    const { version, build, size, sha256 } = release
    if (typeof version !== 'string' || !/^\d+\.\d+\.\d+$/.test(version) || versions.has(version)
      || !Number.isSafeInteger(build) || build <= last || !validDigest(sha256)
      || !Number.isSafeInteger(size) || size <= 0 || size > maxFile) {
      throw new Error('Invalid Mac release. Check the version, increasing build, byte count and SHA-256.')
    }
    versions.add(version)
    last = build
  }
  if (feed !== null && (!validDigest(feed.sha256) || !releases.some(r => r.build === feed.build)
    || !Number.isSafeInteger(feed.size) || feed.size < 1 || feed.size > 64 * 1024)) {
    throw new Error('The signed feed must reference a registered build and pin the XML digest.')
  }
}

async function fetchImage(release, get) {
  const source = 'https://github.com/851-labs/lil-code/releases/download/v' + release.version + '/' + imageName(release)
  const options = {
    redirect: 'manual', cache: 'no-store', credentials: 'omit', signal: AbortSignal.timeout(60_000),
    headers: { 'Accept-Encoding': 'identity', Accept: 'application/octet-stream' },
  }
  let response = await get(source, options)
  if (response.status === 302) {
    await response.body?.cancel()
    const cdn = new URL(response.headers.get('location'))
    // GitHub's public repository ID for 851-labs/lil-code. Never log the temporary CDN query.
    if (cdn.origin !== 'https://release-assets.githubusercontent.com' || cdn.username || cdn.password
      || !/^\/github-production-release-asset\/1501584152\/[a-f0-9-]+$/.test(cdn.pathname)) {
      throw new Error('Unexpected GitHub release redirect')
    }
    response = await get(cdn.href, options)
  }
  const encoding = response.headers.get('content-encoding')
  const length = response.headers.get('content-length')
  if (response.status !== 200 || !response.body || (encoding && encoding !== 'identity')
    || (length !== null && Number(length) !== release.size)) throw new Error('Unexpected image response')

  const bytes = Buffer.alloc(release.size)
  let offset = 0
  for await (const part of response.body) {
    if (offset + part.length > release.size) throw new Error('Oversized image')
    bytes.set(part, offset)
    offset += part.length
  }
  if (offset !== release.size || digest(bytes) !== release.sha256) throw new Error('Image mismatch')
  return bytes
}

async function readFeed(root, feed, releases) {
  const bytes = await readFile(join(root, 'release/appcast.xml'))
  const image = releases.find(release => release.build === feed.build)
  const enclosure = `<enclosure url="https://code.lil.tech${imagePath(image)}" length="${image.size}"`
  if (bytes.length !== feed.size || digest(bytes) !== feed.sha256 || !bytes.includes(enclosure)
    || !bytes.includes(`<sparkle:version>${image.build}</sparkle:version>`)
    || !bytes.includes('<!-- sparkle-signatures:\n')) throw new Error('Signed appcast mismatch')
  return bytes
}

// Validate before changing the deployment tree. npm runs Wrangler only on success.
export async function stageUpdates(root, { releases = macReleases, feed = signedFeed, get = fetch } = {}) {
  checkManifest(releases, feed)
  if (!releases.length) return
  const dist = join(root, 'dist')
  const scratch = await mkdtemp(join(dist, '.verified-'))
  try {
    for (const release of releases) {
      // Suppress network error details which can contain a temporary asset URL.
      const bytes = await fetchImage(release, get).catch(() => {
        throw new Error('Could not fetch and verify ' + imageName(release) + '. Deployment stopped.')
      })
      const target = join(scratch, imagePath(release).slice(previewPrefix.length))
      await mkdir(dirname(target), { recursive: true })
      await writeFile(target, bytes, { flag: 'wx' })
    }
    if (feed) await writeFile(join(scratch, 'appcast.xml'), await readFeed(root, feed, releases))
    const destination = join(dist, previewPrefix.slice(1, -1))
    await mkdir(dirname(destination), { recursive: true })
    await rm(destination, { recursive: true, force: true })
    await rename(scratch, destination)
  } finally {
    await rm(scratch, { recursive: true, force: true })
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await stageUpdates(fileURLToPath(new URL('../', import.meta.url)))
}
