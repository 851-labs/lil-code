import { guides, type Guide } from './guides.ts'
import { methodId, type Method } from './reference.ts'

function includesWords(text: string, query: string) {
  const lower = text.toLowerCase()
  return query.trim().toLowerCase().split(/\s+/).every(word => lower.includes(word))
}

export function methodMatches(method: Method, query: string) {
  return includesWords([
    method.name, method.grant, method.summary, ...method.required, ...method.optional, ...method.result,
  ].join(' '), query)
}

export function filterReference(guide: Guide, query: string): Guide {
  if (!query.trim()) return guide
  return {
    ...guide,
    sections: guide.sections.flatMap(section => {
      if (!section.methods) return []
      const methods = section.methods.filter(method => methodMatches(method, query))
      return methods.length ? [{ ...section, methods }] : []
    }),
  }
}

type Result = Pick<Guide, 'path' | 'title' | 'icon'> & {
  hash?: string
  detail?: string
  score: number
}

const index = guides.map(guide => ({
  guide,
  sections: guide.sections.map(section => ({
    section,
    content: [section.title, section.macRelease && 'Download for Mac DMG Apple silicon SHA-256 checksum', ...section.blocks.map(block => {
      if (typeof block === 'string') return block
      if ('download' in block) return 'Download ' + block.download
      return 'rows' in block ? block.rows.flat().join(' ') : block.code
    })].join(' '),
  })),
}))

export function searchGuides(input: string): Result[] {
  const query = input.trim().toLowerCase()
  const results: Result[] = []
  for (const { guide, sections } of index) {
    const { path, title, icon } = guide
    const lower = title.toLowerCase()
    const score = lower === query ? 100 : lower.startsWith(query + ' ') ? 95 : lower.includes(query) ? 80 : 0
    const download = guide.download && includesWords('Download ' + guide.download, query)
    if (!query || score || download || includesWords(guide.lead, query)) {
      results.push({ path, title, icon, score: score || (download ? 50 : 15) })
    }
    if (!query) continue
    for (const { section, content } of sections) {
      if (section.id === 'overview' && includesWords(content, query)) {
        if (!results.some(result => result.path === path && !result.hash)) {
          results.push({ path, title, icon, score: content.toLowerCase().includes(query) ? 65 : 25 })
        }
      } else if (includesWords(content, query)) {
        const inHeading = section.title.toLowerCase().includes(query)
        results.push({ path, title: section.title, icon, hash: section.id, detail: title, score: inHeading ? 70 : content.toLowerCase().includes(query) ? 40 : 20 })
      }
      for (const method of section.methods ?? []) {
        if (!methodMatches(method, query)) continue
        const rank = method.name === query ? 110 : method.name.startsWith(query) ? 75 : method.name.includes(query) ? 55 : 5
        results.push({ path, title: method.name, icon, hash: methodId(method.name), detail: title, score: rank })
      }
    }
  }
  return results.sort((a, b) => b.score - a.score)
}
