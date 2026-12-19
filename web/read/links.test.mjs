// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Where a link in a chapter goes: the module has made a link to another document of the book its path in
// the book (as the spine has it, percent-encoded, with its # part).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { isNoteLink, resolveLink } from './links.ts'

const spine = ['OEBPS/text/one.xhtml', 'OEBPS/text/two%20b.xhtml', 'OEBPS/text/three b.xhtml']

test('a link to another chapter is that chapter, with the place in it', () => {
  assert.deepEqual(resolveLink(spine, 0, 'OEBPS/text/one.xhtml'), { kind: 'place', chapter: 0, anchor: '' })
  assert.deepEqual(resolveLink(spine, 0, 'OEBPS/text/two%20b.xhtml#n1'), { kind: 'place', chapter: 1, anchor: 'n1' })
  // The spine may have the name as the archive does, with the space.
  assert.deepEqual(resolveLink(spine, 0, 'OEBPS/text/three%20b.xhtml#x'), { kind: 'place', chapter: 2, anchor: 'x' })
  // An id with marks in it is its text.
  assert.deepEqual(resolveLink(spine, 0, 'OEBPS/text/one.xhtml#caf%C3%A9'), { kind: 'place', chapter: 0, anchor: 'café' })
})

test('a link to a place in this chapter stays in it', () => {
  assert.deepEqual(resolveLink(spine, 1, '#sec'), { kind: 'place', chapter: 1, anchor: 'sec' })
})

test('web and mail addresses open outside, and nothing else with a scheme does', () => {
  assert.deepEqual(resolveLink(spine, 0, 'https://example.test/a?b#c'), { kind: 'outside', url: 'https://example.test/a?b#c' })
  assert.deepEqual(resolveLink(spine, 0, 'mailto:a@example.test'), { kind: 'outside', url: 'mailto:a@example.test' })
  for (const bad of ['javascript:alert(1)', 'data:text/html,x', 'file:///etc/passwd', 'JAVASCRIPT:x']) assert.deepEqual(resolveLink(spine, 0, bad), { kind: 'none' }, bad)
})

test('a path that is not in the book goes nowhere', () => {
  for (const no of ['', '   ', 'OEBPS/none.xhtml', '../x.xhtml', 'OEBPS/text/one.xhtml%zz']) assert.deepEqual(resolveLink(spine, 0, no), { kind: 'none' }, no)
})

test('a footnote link says so by its role or by looking like a mark', () => {
  assert.ok(isNoteLink('noteref', null, 'x'))
  assert.ok(isNoteLink(null, 'doc-noteref', 'x'))
  for (const t of ['1', '[12]', '*', '†', 'iv']) assert.ok(isNoteLink(null, null, t), t)
  assert.ok(!isNoteLink(null, null, 'see chapter two'))
})
