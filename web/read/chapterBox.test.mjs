// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The selection shim: a selection in a shadow root is found the way each browser keeps it (the root's own
// getSelection in Chrome, composed ranges in Safari, the document's selection elsewhere). Putting a chapter in a
// real shadow root is checked in a browser (scripts/browser.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { resolveResources, selectedRange, schemeCss } from './chapterBox.ts'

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

test('a chapter\'s pictures and fonts are named by the address the host gives', async () => {
  const asked = []
  const urlOf = async (path) => (asked.push(path), `http://host/api/reader/5/chapter?path=${encodeURIComponent(path)}&sig=1`)
  const html = '<img src="wkres:OEBPS/a%20b.png"><style>@font-face{src:url(wkres:OEBPS/f.ttf)}.x{background:url(wkres:OEBPS/a%20b.png)}</style>'
  const out = await resolveResources(html, urlOf)
  assert.ok(!out.includes('wkres:'), out)
  assert.ok(out.includes('src="http://host/api/reader/5/chapter?path=OEBPS%2Fa%20b.png&sig=1"'), out)
  assert.deepEqual(asked.sort(), ['OEBPS/a b.png', 'OEBPS/f.ttf'], 'each path once, decoded')
  // Nothing to resolve is nothing asked; an address that can't be had leaves the place empty.
  assert.equal(await resolveResources('<p>words</p>', () => { throw new Error('no') }), '<p>words</p>')
  assert.equal(await resolveResources('<img src="wkres:a.png">', () => Promise.reject(new Error('no'))), '<img src="">')
})

test('a book\'s colour scheme rules follow the page', () => {
  const css = '@media (prefers-color-scheme: dark){img{filter:invert(1)}}'
  assert.equal(schemeCss(css, false), '@media (max-width:0px){img{filter:invert(1)}}')
  assert.equal(schemeCss(css, true), '@media (min-width:0px){img{filter:invert(1)}}')
})
