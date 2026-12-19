const prefix = '/updates/macos/preview/'
const image = /^downloads\/[0-9a-f]{64}\/Lil-Code-\d+\.\d+\.\d+-[1-9]\d*-arm64\.dmg$/
const missing = () => new Response(null, { status: 404, headers: { 'Cache-Control': 'no-store' } })

export default {
  async fetch(request: Request, { ASSETS }: { ASSETS: Pick<typeof globalThis, 'fetch'> }) {
    const { pathname } = new URL(request.url)
    if (!pathname.startsWith(prefix)) return ASSETS.fetch(request)

    const name = pathname.slice(prefix.length)
    const feed = name === 'appcast.xml'
    if (!feed && !image.test(name)) return missing()
    if (request.method !== 'GET' && request.method !== 'HEAD') return missing()

    // Ask for the exact object. A conditional request could mask the SPA fallback with a 304.
    const asset = await ASSETS.fetch(request.url, {
      method: request.method,
      redirect: 'manual',
      headers: { 'Accept-Encoding': 'identity' },
    })
    if (asset.status === 404) return missing()
    // Only a missing feed permits a first release. Never turn a service error into a 404.
    const encoding = asset.headers.get('Content-Encoding')
    if (asset.status !== 200 || (encoding && encoding !== 'identity')) return new Response(null, { status: 502 })
    if (asset.headers.get('Content-Type')?.startsWith('text/html')) return missing()

    const response = new Response(asset.body, asset)
    response.headers.set('Content-Encoding', 'identity')
    response.headers.set('Content-Type', feed ? 'application/xml' : 'application/octet-stream')
    response.headers.set('Cache-Control', feed
      ? 'no-cache, no-transform'
      : 'public, max-age=31536000, immutable, no-transform')
    response.headers.set('X-Content-Type-Options', 'nosniff')
    return response
  },
}
