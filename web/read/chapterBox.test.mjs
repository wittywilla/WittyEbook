// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The selection shim: a selection in a shadow root is found the way each browser keeps it (the root's own
// getSelection in Chrome, composed ranges in Safari, the document's selection elsewhere). Putting a chapter in a
// real shadow root is checked in a browser (scripts/browser.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { selectedRange } from './chapterBox.ts'

const range = (text, collapsed = false) => ({ collapsed, toString: () => text, setStart() {}, setEnd() {} })
const inside = { contains: () => true }
const outside = { contains: () => false }

test("Chrome: the shadow root's own selection", () => {
  const r = range('words')
  const root = { getSelection: () => ({ rangeCount: 1, isCollapsed: false, getRangeAt: () => r }) }
  assert.equal(selectedRange({ root }, { getSelection: () => null }), r)
})

test('composed ranges see into the shadow root, and a range outside it is not the reader\'s', () => {
  const made = []
  const doc = {
    createRange: () => { const r = range('x'); made.push(r); return r },
    getSelection: () => ({ rangeCount: 1, getComposedRanges: () => [{ collapsed: false, startContainer: 'a', startOffset: 1, endContainer: 'b', endOffset: 2 }] }),
  }
  assert.equal(selectedRange({ root: { ...inside } }, doc), made[0])
  assert.equal(selectedRange({ root: { ...outside } }, doc), null)
  const empty = { createRange: () => range(''), getSelection: () => ({ rangeCount: 1, getComposedRanges: () => [] }) }
  assert.equal(selectedRange({ root: { ...inside } }, empty), null)
})

test('elsewhere the document\'s selection is used when it is in the root', () => {
  const r = { collapsed: false, startContainer: 'n' }
  const doc = { getSelection: () => ({ rangeCount: 1, getRangeAt: () => r }) }
  assert.equal(selectedRange({ root: { ...inside } }, doc), r)
  assert.equal(selectedRange({ root: { ...outside } }, doc), null)
  assert.equal(selectedRange({ root: { ...inside } }, { getSelection: () => ({ rangeCount: 0 }) }), null)
  assert.equal(selectedRange({ root: { ...inside } }, { getSelection: () => null }), null)
})

test('a collapsed selection is none', () => {
  const root = { getSelection: () => ({ rangeCount: 1, isCollapsed: true, getRangeAt: () => range('') }), contains: () => true }
  assert.equal(selectedRange({ root }, { getSelection: () => ({ rangeCount: 1, getRangeAt: () => range('', true) }) }), null)
})
