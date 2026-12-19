// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// The reader kit of WittyModule (sdk/ts/reader.js at ac2013e), changed in the three ways WittyEbook
// needs, and no others:
//
//  - A book of any format the module reads is a book of chapters (`epub`): the kit built that only
//    for format `epub`, and WittyEbook reads thirteen formats the same way.
//  - Annotations, the reader settings and definitions are the module's own person routes (api.json:
//    listAnnotations, addAnnotation, updateAnnotation, deleteAnnotation, getReaderSettings,
//    putReaderSettings, defineWord), called with `witty.call`. The host bridge is dropping its
//    `reader.annotations`, `reader.settings` and `reader.define`.
//  - Progress is saved a moment after the last turn, not at every one (the host keeps every call),
//    and at once when the page is hidden.
//
// When the SDK revision with these in it lands, this file goes and the kit is copied again.

/** How long the kit keeps an address: less than the 10 minutes it lasts. */
const KEEP = 8 * 60 * 1000

/** How long after the last turn the place is saved, in milliseconds. */
export const SAVE_AFTER = 1500

/** Whether a call was refused because the module has no dictionary (WM4017). */
const noDictionary = (e) => e?.problem?.code === 'WM4017' || e?.data?.code === 'WM4017' || e?.code === 'WM4017'

/**
 * Builds the reader host of the book this view was opened for. It fails when the view wasn't
 * opened for a book (`witty.params` has no `item`).
 * @param {any} witty what `connect()` answered
 * @param {{ fetch?: typeof fetch, now?: () => number, setTimeout?: typeof setTimeout, clearTimeout?: typeof clearTimeout }} [env] for tests
 */
export async function readerHost(witty, { fetch: get = globalThis.fetch, now = Date.now, setTimeout: later = globalThis.setTimeout, clearTimeout: cancel = globalThis.clearTimeout } = {}) {
  const p = witty.params
  if (!p || typeof p.item !== 'string' || typeof p.format !== 'string' || !p.book) {
    throw Object.assign(new Error('This view was not opened for a book: the host gives a reader its item, format and book'), { name: 'WittyError' })
  }
  const r = witty.reader
  const item = p.item
  const quiet = (call) => call.then(() => {}, () => {})

  /** Addresses, each kept until it is about to run out, and asked for once at a time. */
  const kept = (ask) => {
    const have = new Map()
    return {
      url(k, fresh = false) {
        const h = have.get(k)
        if (h && !fresh && now() - h.at < KEEP) return h.url
        const url = ask(k).then((a) => a.url)
        have.set(k, { at: now(), url })
        url.catch(() => have.get(k)?.url === url && have.delete(k))
        return url
      },
    }
  }

  // The place is saved a moment after the last turn.
  let waiting = null
  let timer = 0
  const flush = () => {
    cancel(timer)
    timer = 0
    if (!waiting) return
    const [position, total] = waiting
    waiting = null
    void quiet(r.progress(position, total))
  }
  if (typeof document !== 'undefined') document.addEventListener('visibilitychange', () => document.visibilityState === 'hidden' && flush())

  const base = { path: { item } }
  /** @type {any} */
  const host = {
    key: p.key,
    book: p.book,
    format: p.format,
    ...(p.reading !== undefined && { reading: p.reading }),
    start: p.start ?? 0,
    saveProgress: (position, total) => {
      waiting = [position, total]
      cancel(timer)
      timer = later(flush, SAVE_AFTER)
    },
    flushProgress: flush,
    annotations: {
      list: async () => (await witty.call('listAnnotations', base)).annotations,
      add: async (a) => {
        // The module makes the id and the time.
        const { id, itemId, created, ...fields } = a
        return (await witty.call('addAnnotation', { ...base, body: { ...fields, kind: fields.kind ?? 'bookmark' } })).annotation
      },
      update: async (a, patch) => {
        const { color, note } = { ...a, ...patch }
        await witty.call('updateAnnotation', { path: { item, id: String(a.id) }, body: { color, note } })
      },
      remove: async (a) => {
        await witty.call('deleteAnnotation', { path: { item, id: String(a.id) } })
      },
    },
    toast: (message) => void quiet(witty.notify(message)),
    close: () => {
      flush()
      void quiet(witty.close())
    },
    report: (level, message, detail) => void quiet(r.report(level, message, detail)),
    settings: { get: () => ({}), save: () => {} },
  }

  // The reader settings of this person: the rows of the Books settings page, and what the reader keeps.
  let values = {}
  let dictionary = false
  try {
    const got = await witty.call('getReaderSettings')
    values = got.values ?? {}
    dictionary = got.dictionary === true
  } catch {
    // Nothing is saved, or the module can't say: the reader starts with its own defaults.
  }
  let saving = Promise.resolve()
  host.settings = {
    get: () => ({ ...values }),
    save: (_module, changes) => {
      values = { ...values, ...changes }
      const all = values
      // One after the other, so the last save is the one that is kept.
      saving = saving.then(() => witty.call('putReaderSettings', { body: { values: all } })).then(() => {}, () => host.report('warn', 'the reader settings could not be saved'))
    },
  }

  if (p.format === 'pdf') {
    host.pdf = { url: (await r.file()).url }
  } else if (p.format === 'cbz') {
    const pages = kept((n) => r.page(n))
    host.comic = { pages: (await r.info()).pages ?? 0, pageUrl: (n) => pages.url(n) }
  } else {
    const chapters = kept((path) => r.chapter(path))
    const info = await r.info()
    host.epub = {
      info: { spine: info.spine ?? [], toc: info.toc ?? [], words: info.words ?? [], language: info.language ?? '' },
      chapterUrl: (path) => chapters.url(path),
      async chapterHtml(path) {
        // An address that ran out is asked for again, once.
        for (let again = false; ; again = true) {
          const res = await get(await chapters.url(path, again)).catch(() => null)
          if (res?.ok) return res.text()
          if (again) throw new Error(`HTTP ${res?.status ?? 'unreachable'}`)
        }
      },
      search: async (q) => (await r.search(q)).hits,
    }
  }

  // A dictionary is there when the module says so: it is the administrator's choice.
  if (dictionary) {
    host.define = async (word) => {
      try {
        return (await witty.call('defineWord', { query: { word } })).definitions
      } catch (e) {
        if (noDictionary(e)) host.define = undefined
        throw e
      }
    }
  }
  return host
}
