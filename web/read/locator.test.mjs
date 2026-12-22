// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The place in a book is "<chapter>.<fraction>", and a saved place opens where it was.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fromLocator, locator, MOST } from './locator.ts'

test('a place is the chapter and how far into its text', () => {
  assert.equal(locator(3, 0.25), 3.25)
  assert.equal(locator(0, 0), 0)
  assert.equal(locator(2, 0.123456), 2.1235, 'four places are enough')
})

test('a fraction never reaches the next chapter, and nonsense is the start', () => {
  assert.equal(locator(4, 1), 4 + MOST)
  assert.equal(locator(4, 7), 4 + MOST)
  assert.equal(locator(4, -2), 4)
  assert.equal(locator(4, Number.NaN), 4)
  assert.ok(Math.floor(locator(4, 1)) === 4)
})

test('a saved place opens in its chapter, at its fraction', () => {
  const a = fromLocator(3.25, 10)
  assert.equal(a.chapter, 3)
  assert.ok(Math.abs(a.fraction - 0.25) < 1e-9)
  assert.deepEqual(fromLocator(0, 10), { chapter: 0, fraction: 0 })
  assert.deepEqual(fromLocator(-1, 10), { chapter: 0, fraction: 0 })
  assert.deepEqual(fromLocator(Number.NaN, 10), { chapter: 0, fraction: 0 })
  // A book that now has fewer chapters opens at its last, from its start.
  assert.deepEqual(fromLocator(12.5, 10), { chapter: 9, fraction: 0 })
})

test('what is saved is what is read back', () => {
  for (const [c, f] of [[0, 0], [5, 0.5], [9, 0.9999], [2, 0.0001]]) {
    const back = fromLocator(locator(c, f), 10)
    assert.equal(back.chapter, c)
    assert.ok(Math.abs(back.fraction - f) < 1e-4, `${c}.${f}`)
  }
})
