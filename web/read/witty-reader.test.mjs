// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The reader kit as WittyEbook uses it: chapters are fetched as HTML, notes and settings go to the module's own
// routes, and the place is saved a moment after the last turn.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readerHost, SAVE_AFTER } from './witty-reader.js'

/** A made-up bridge that answers like the host and the module, and says what it was asked. */
function bridge({ dictionary = true, settings = { values: { layout: 'book' } }, problems = {} } = {}) {
  const log = []
  const witty = {
    params: { item: '5', format: 'mobi', key: 'k1', book: { title: 'T' }, start: 1.5 },
    notify: async (m) => log.push(['notify', m]),
    close: async () => log.push(['close']),
    call: async (op, a = {}) => {
      log.push(['call', op, a])
      if (problems[op]) throw Object.assign(new Error('no'), { problem: problems[op] })
      if (op === 'getReaderSettings') return { ...settings, dictionary }
      if (op === 'listAnnotations') return { annotations: [{ id: 1, kind: 'bookmark' }] }
      if (op === 'addAnnotation') return { annotation: { id: 2, created: 1, ...a.body } }
      if (op === 'defineWord') return { definitions: [{ word: a.query.word }] }
      return {}
    },
    reader: {
      info: async () => ({ spine: ['c0001.xhtml', 'c0002.xhtml'], toc: [{ title: 'One', href: 'c0001.xhtml' }], words: [10, 20], language: 'en' }),
      chapter: async (path) => ({ url: `http://host/api/reader/t/${path}` }),
      search: async (q) => ({ hits: [{ chapter: 0, snippet: q, quote: q, prefix: '' }] }),
      progress: async (position, total) => log.push(['progress', position, total]),
      report: async (...a) => log.push(['report', ...a]),
    },
  }
  return { witty, log }
}

const timers = () => {
  const t = { all: new Map(), n: 0, setTimeout: (f) => { t.all.set(++t.n, f); return t.n }, clearTimeout: (i) => { t.all.delete(i) }, run() { const f = [...t.all.values()]; t.all.clear(); f.forEach((x) => x()) } }
  return t
}

test('a book of any format is a book of chapters, fetched as HTML', async () => {
  const { witty } = bridge()
  const asked = []
  const fetch = async (url) => { asked.push(url); return { ok: true, text: async () => '<p>words</p>' } }
  const host = await readerHost(witty, { fetch })
  assert.equal(host.format, 'mobi')
  assert.deepEqual(host.epub.info, { spine: ['c0001.xhtml', 'c0002.xhtml'], toc: [{ title: 'One', href: 'c0001.xhtml' }], words: [10, 20], language: 'en' })
  assert.equal(await host.epub.chapterHtml('c0002.xhtml'), '<p>words</p>')
  assert.deepEqual(asked, ['http://host/api/reader/t/c0002.xhtml'])
  assert.equal(host.start, 1.5)
  assert.deepEqual(await host.epub.search('lamp'), [{ chapter: 0, snippet: 'lamp', quote: 'lamp', prefix: '' }])
})

test('a chapter whose address ran out is asked for again once', async () => {
  const { witty } = bridge()
  let n = 0
  const host = await readerHost(witty, { fetch: async () => (++n === 1 ? { ok: false, status: 403 } : { ok: true, text: async () => 'ok' }) })
  assert.equal(await host.epub.chapterHtml('c0001.xhtml'), 'ok')
  await assert.rejects(readerHost(witty, { fetch: async () => ({ ok: false, status: 404 }) }).then((h) => h.epub.chapterHtml('c0001.xhtml')), /HTTP 404/)
})

test('the notes are the module\'s own routes, as this person, for this book', async () => {
  const { witty, log } = bridge()
  const host = await readerHost(witty)
  assert.deepEqual(await host.annotations.list(), [{ id: 1, kind: 'bookmark' }])
  const made = await host.annotations.add({ kind: 'highlight', id: 99, created: 5, itemId: 7, quote: 'q', chapter: 1 })
  assert.deepEqual(made, { id: 2, created: 1, kind: 'highlight', quote: 'q', chapter: 1 }, 'the module makes the id and the time')
  await host.annotations.update({ id: 2, color: 'blue', note: '' }, { note: 'n' })
  await host.annotations.remove({ id: 2 })
  const calls = log.filter((l) => l[0] === 'call').map((l) => [l[1], l[2]])
  assert.deepEqual(calls.slice(-2), [
    ['updateAnnotation', { path: { item: '5', id: '2' }, body: { color: 'blue', note: 'n' } }],
    ['deleteAnnotation', { path: { item: '5', id: '2' } }],
  ])
  assert.deepEqual(calls.find((c) => c[0] === 'listAnnotations')[1], { path: { item: '5' } })
})

test('settings are read once and saved one after the other, merged', async () => {
  const { witty, log } = bridge()
  const host = await readerHost(witty)
  assert.deepEqual(host.settings.get('wittyebook'), { layout: 'book' })
  host.settings.save('wittyebook', { font: 'serif' })
  host.settings.save('wittyebook', { textSize: 120 })
  await new Promise((r) => setTimeout(r, 10))
  const saved = log.filter((l) => l[1] === 'putReaderSettings').map((l) => l[2].body.values)
  assert.deepEqual(saved.at(-1), { layout: 'book', font: 'serif', textSize: 120 })
  assert.deepEqual(host.settings.get('wittyebook'), { layout: 'book', font: 'serif', textSize: 120 })
})

test('the place is saved a moment after the last turn, and at once when the book closes', async () => {
  const { witty, log } = bridge()
  const t = timers()
  const host = await readerHost(witty, { setTimeout: t.setTimeout, clearTimeout: t.clearTimeout })
  assert.ok(SAVE_AFTER >= 1000)
  host.saveProgress(0.1, 2)
  host.saveProgress(0.2, 2)
  host.saveProgress(1.3, 2)
  assert.deepEqual(log.filter((l) => l[0] === 'progress'), [], 'nothing is saved while pages are turning')
  t.run()
  assert.deepEqual(log.filter((l) => l[0] === 'progress'), [['progress', 1.3, 2]], 'one call, with the last place')
  host.saveProgress(1.4, 2)
  host.close()
  assert.deepEqual(log.filter((l) => l[0] === 'progress').at(-1), ['progress', 1.4, 2])
  assert.ok(log.some((l) => l[0] === 'close'))
})

test('definitions are there when the module says so, and not asked for when it does not', async () => {
  const on = await readerHost(bridge().witty)
  assert.deepEqual(await on.define('lamp'), [{ word: 'lamp' }])
  const off = await readerHost(bridge({ dictionary: false }).witty)
  assert.equal(off.define, undefined)
  // The module has no dictionary after all: the button goes.
  const gone = await readerHost(bridge({ problems: { defineWord: { code: 'WM4017' } } }).witty)
  await assert.rejects(gone.define('lamp'))
  assert.equal(gone.define, undefined)
})

test('a view that was not opened for a book says so', async () => {
  const { witty } = bridge()
  witty.params = {}
  await assert.rejects(readerHost(witty), /not opened for a book/)
})
