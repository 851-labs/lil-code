import {
  imageName, imagePath, macReleases, previewPrefix, signedFeed,
  type MacRelease, type SignedFeed,
} from './releases.ts'

type Bindings = { ASSETS: Pick<typeof globalThis, 'fetch'> }
const empty = (status: 404 | 502) =>
  new Response(null, { status, headers: { 'Cache-Control': 'no-store' } })

export function previewWorker(releases: readonly MacRelease[], feed: SignedFeed | null) {
  const images = new Map(releases.map(release => [imagePath(release), release]))
  return {
    async fetch(request: Request, { ASSETS }: Bindings) {
      const url = new URL(request.url)
      if (!url.pathname.startsWith(previewPrefix)) return ASSETS.fetch(request)

      if (request.method !== 'GET' && request.method !== 'HEAD') return empty(404)
      const image = images.get(url.pathname)
      const approved = url.pathname === previewPrefix + 'appcast.xml' ? feed : image
      if (!approved) return empty(404)

      // The deploy step checks the bytes. Never forward caller cookies, ranges or validators.
      url.search = ''
      try {
        const asset = await ASSETS.fetch(url.href, {
          method: request.method, redirect: 'manual', headers: { 'Accept-Encoding': 'identity' },
        })
        // A missing registered object is a deployment fault. Only an absent feed permits a first release.
        const encoding = asset.headers.get('Content-Encoding')
        const size = asset.headers.get('Content-Length')
        if (asset.status !== 200 || (encoding && encoding !== 'identity')
          || asset.headers.get('Content-Type')?.toLowerCase().startsWith('text/html')
          || (size !== null && Number(size) !== approved.size)
          || (request.method === 'GET' && !asset.body)) return empty(502)

        const response = new Response(request.method === 'HEAD' ? null : asset.body, asset)
        // The assets binding can omit the length on HEAD. Use the verified byte count.
        response.headers.set('Content-Length', String(approved.size))
        response.headers.set('Content-Encoding', 'identity')
        response.headers.set('Content-Type', image ? 'application/octet-stream' : 'application/xml')
        response.headers.set('Cache-Control', image
          ? 'public, max-age=31536000, immutable, no-transform'
          : 'no-cache, no-transform')
        response.headers.set('X-Content-Type-Options', 'nosniff')
        if (image) response.headers.set('Content-Disposition', `attachment; filename="${imageName(image)}"`)
        return response
      } catch {
        return empty(502)
      }
    },
  }
}

export default previewWorker(macReleases, signedFeed)
