// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { booksOf, MOST_BOOKS, withBook } from './bookChoices.ts'

test('a book\'s own choices are set, replaced and taken away', () => {
  let b = withBook({}, 'a', { textSize: 120 })
  b = withBook(b, 'b', { layout: 'scroll' })
  assert.deepEqual(b, { a: { textSize: 120 }, b: { layout: 'scroll' } })
  b = withBook(b, 'a', { textSize: 140 })
  assert.deepEqual(Object.keys(b), ['b', 'a'], 'the one set last is the newest')
  assert.deepEqual(withBook(b, 'b', null), { a: { textSize: 140 } })
})

test('only the latest books are kept', () => {
  let b = {}
  for (let i = 0; i < MOST_BOOKS + 5; i++) b = withBook(b, `k${i}`, { margins: i % 7 })
  const keys = Object.keys(b)
  assert.equal(keys.length, MOST_BOOKS)
  assert.equal(keys[0], 'k5')
  assert.equal(keys.at(-1), `k${MOST_BOOKS + 4}`)
})

test('what is not a map of books is none', () => {
  for (const v of [undefined, {}, { books: null }, { books: [] }, { books: 'x' }]) assert.deepEqual(booksOf(v), {})
  assert.deepEqual(booksOf({ books: { a: { x: 1 } } }), { a: { x: 1 } })
})
