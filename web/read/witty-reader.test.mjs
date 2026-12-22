// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The SDK's reader host as WittyEbook uses it: a book of any format is a book of chapters, fetched as HTML,
// and the place is saved a moment after the last turn. (Annotations, settings and definitions are WittyInk's
// adaptHost, tested there.)
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readerHost, SAVE_AFTER } from './witty-reader.js'

function bridge(params = {}) {
  const log = []
  const witty = {
    params: { item: '5', format: 'mobi', key: 'k1', book: { title: 'T' }, start: 1.5, ...params },
    notify: async (m) => log.push(['notify', m]),
    close: async () => log.push(['close']),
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
  const host = await readerHost(witty, { fetch: async (url) => (asked.push(url), { ok: true, text: async () => '<p>words</p>' }) })
  assert.equal(host.format, 'mobi')
  assert.deepEqual(host.epub.info, { spine: ['c0001.xhtml', 'c0002.xhtml'], toc: [{ title: 'One', href: 'c0001.xhtml' }], words: [10, 20], language: 'en' })
  assert.equal(await host.epub.chapterHtml('c0002.xhtml'), '<p>words</p>')
  assert.deepEqual(asked, ['http://host/api/reader/t/c0002.xhtml'])
  assert.equal(host.start, 1.5)
  assert.deepEqual(await host.epub.search('lamp'), [{ chapter: 0, snippet: 'lamp', quote: 'lamp', prefix: '' }])
})

test('a chapter whose address ran out is asked for again once', async () => {
  let n = 0
  const host = await readerHost(bridge().witty, { fetch: async () => (++n === 1 ? { ok: false, status: 403 } : { ok: true, text: async () => 'ok' }) })
  assert.equal(await host.epub.chapterHtml('c0001.xhtml'), 'ok')
  const gone = await readerHost(bridge().witty, { fetch: async () => ({ ok: false, status: 404 }) })
  await assert.rejects(gone.epub.chapterHtml('c0001.xhtml'), /HTTP 404/)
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

test('a view that was not opened for a book says so', async () => {
  const { witty } = bridge()
  witty.params = {}
  await assert.rejects(readerHost(witty), /not opened for a book/)
})

test('a book that cannot be read gives the reason', async () => {
  const { witty } = bridge()
  witty.reader.info = async () => { throw Object.assign(new Error('The book is damaged.'), { problem: { code: 'damaged', status: 422, fix: 'Copy it again.' } }) }
  const host = await readerHost(witty)
  assert.equal(host.epub, undefined)
  assert.deepEqual(host.failure, { message: 'The book is damaged.', code: 'damaged', status: 422, fix: 'Copy it again.' })
})
