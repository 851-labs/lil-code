// Generate only public method metadata from the server's offline API export.
// Omit runtime values, examples and schema defaults from the browser bundle.
import { deepStrictEqual, equal, match, ok } from 'node:assert/strict'
import { readFileSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

export function publicMethods({ version, methods, descriptions }) {
  equal(version, 1, 'Expected Lil Code protocol v1')
  ok(methods.length > 0)
  equal(new Set(methods.map(m => m.name)).size, methods.length, 'Duplicate method')
  deepStrictEqual(descriptions.map(d => d.method), methods, 'Discovery and descriptions disagree')

  return descriptions.map(({ method, inputSchema, resultSchema }) => {
    const { name, summary, grant, mutation } = method
    match(name, /^[a-z]+(?:\.[a-z]+)+$/)
    match(grant, /^[a-zA-Z]+$/)
    ok(typeof summary === 'string' && summary.trim())
    equal(inputSchema.type, 'object')
    equal(resultSchema.type, 'object')
    const fields = Object.keys(inputSchema.properties ?? {})
    const required = inputSchema.required ?? []
    ok(required.every(key => fields.includes(key)), name)
    equal(required.includes('requestId'), mutation, name)
    const optional = fields.filter(field => !required.includes(field))
    return { name, summary, grant, mutation, required, optional, result: Object.keys(resultSchema.properties ?? {}) }
  }).sort((a, b) => a.name.localeCompare(b.name, 'en'))
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const catalog = publicMethods(JSON.parse(readFileSync(0, 'utf8')))
  const output = '[\n' + catalog.map(m => '  ' + JSON.stringify(m)).join(',\n') + '\n]\n'
  const file = new URL('../src/methods.json', import.meta.url)
  if (process.argv.includes('--check')) {
    equal(readFileSync(file, 'utf8') === output, true, 'Refresh the method reference with npm run import:api')
  } else {
    writeFileSync(file, output)
  }
  console.log('Verified ' + catalog.length + ' API methods')
}
