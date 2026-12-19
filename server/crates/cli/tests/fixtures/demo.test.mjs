// Run with node --test in an approved, disposable project copy.
import assert from 'node:assert/strict'
import { readFileSync, writeFileSync } from 'node:fs'
import { test } from 'node:test'

test('the approved change is visible', () => {
  assert.equal(readFileSync('demo.txt', 'utf8'), 'fixed\n')
})

test('test output stays in the scratch copy', () => {
  writeFileSync('demo.txt', 'temporary')
  assert.equal(readFileSync('demo.txt', 'utf8'), 'temporary')
})
