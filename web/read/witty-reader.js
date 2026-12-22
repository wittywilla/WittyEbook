// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// The reader kit: the book a reader view was opened for, as one object.
//
//   import { connect } from './witty.js'
//   import { readerHost } from './witty-reader.js'
//   const host = await readerHost(await connect())
//
// It needs nothing but the bridge: copy this file next to witty.js (the bridge) in the view. It
// holds what the host knows of the book. A person's notes, reader settings and a dictionary are the
// module's own routes: WittyInk's `adaptHost(witty, host)` adds them, or call them with `witty.call`.

/**
 * @typedef {import('./bridge.js').BookMeta} BookMeta
 * @typedef {import('./bridge.js').SearchHit} SearchHit
 * @typedef {{ spine: string[], toc: { title: string, href: string }[], words: number[], language: string }} ChaptersInfo
 */

/**
 * What a reader reads its book through. One of `pdf`, `comic` and `epub` is there, by what the book
 * is made of and not by its format's name: a file for pdf.js, pages that are pictures, or chapters
 * of HTML. None is there when `failure` is.
 *
 * @typedef {object} ReaderHost
 * @property {string} key a stable id of the book, for settings that belong to one book
 * @property {BookMeta} book
 * @property {string} format one the reader claims, in lower case: `epub`, `pdf`, `cbz`, `djvu`
 * @property {string} [reading] comics: `ltr`, `rtl` or `webtoon`
 * @property {number} start the saved place: a chapter or page, plus how far into it
 * @property {(position: number, total: number) => void} saveProgress saves the place a moment after the last call, and at once when the page is hidden or the book closes
 * @property {() => void} flushProgress saves a place that waits, now
 * @property {{ url: string }} [pdf]
 * @property {{ pages: number, pageUrl(n: number): Promise<string> }} [comic]
 * @property {{ info: ChaptersInfo, chapterUrl(path: string): Promise<string>, chapterHtml(path: string): Promise<string>, search(q: string): Promise<SearchHit[]> }} [epub]
 * @property {{ message: string, code?: string, status?: number, fix?: string }} [failure] why the book can't be read, to say so: it is damaged, or a tool is missing
 * @property {(message: string) => void} toast
 * @property {() => void} close
 * @property {(level: 'error' | 'warn', message: string, detail?: { stack?: string, page?: string }) => void} report
 */

/** How long the kit keeps an address: less than the 10 minutes it lasts. */
const KEEP = 8 * 60 * 1000

/** How long after the last turn the place is saved, in milliseconds: the host keeps every call. */
export const SAVE_AFTER = 1500

/**
 * Builds the reader host of the book this view was opened for. It fails when the view wasn't opened
 * for a book (`witty.params` has no `item`), or for one its reader entry doesn't claim. A book that
 * can't be read still gives a host, with `failure`.
 * @param {import('./bridge.js').Witty} witty what `connect()` answered
 * @param {{ fetch?: typeof fetch, now?: () => number, setTimeout?: (f: () => void, ms: number) => any, clearTimeout?: (id: any) => void }} [env] for tests
 * @returns {Promise<ReaderHost>}
 */
export async function readerHost(witty, { fetch: get = (...a) => globalThis.fetch(...a), now = Date.now, setTimeout: later = (f, ms) => globalThis.setTimeout(f, ms), clearTimeout: cancel = (id) => globalThis.clearTimeout(id) } = {}) {
  const p = /** @type {any} */ (witty.params)
  if (!p || typeof p.item !== 'string' || typeof p.format !== 'string' || !p.book) {
    throw Object.assign(new Error('This view was not opened for a book: the host gives a reader its item, format and book'), { name: 'WittyError' })
  }
  const r = witty.reader
  const quiet = (/** @type {Promise<unknown>} */ call) => call.then(() => {}, () => {})

  /** Addresses, each kept until it is about to run out, and asked for once at a time. @param {(k: any) => Promise<{ url: string }>} ask */
  const kept = (ask) => {
    const have = new Map()
    return (/** @type {any} */ k, fresh = false) => {
      const h = have.get(k)
      if (h && !fresh && now() - h.at < KEEP) return h.url
      const url = ask(k).then((a) => a.url)
      have.set(k, { at: now(), url })
      url.catch(() => have.get(k)?.url === url && have.delete(k))
      return url
    }
  }

  /** @type {[number, number] | null} */
  let place = null
  /** @type {any} */
  let timer
  const flush = () => {
    cancel(timer)
    if (!place) return
    const [position, total] = place
    place = null
    void quiet(r.progress(position, total))
  }
  globalThis.document?.addEventListener('visibilitychange', () => document.visibilityState === 'hidden' && flush())

  /** @type {ReaderHost} */
  const host = {
    key: p.key,
    book: p.book,
    format: p.format,
    ...(p.reading !== undefined && { reading: p.reading }),
    start: p.start ?? 0,
    saveProgress: (position, total) => {
      place = [position, total]
      cancel(timer)
      timer = later(flush, SAVE_AFTER)
    },
    flushProgress: flush,
    toast: (message) => void quiet(witty.notify(message)),
    close: () => {
      flush()
      void quiet(witty.close())
    },
    report: (level, message, detail) => void quiet(r.report(level, message, detail)),
  }

  try {
    if (p.format === 'pdf') {
      host.pdf = { url: (await r.file()).url }
      return host
    }
    const info = await r.info()
    if (!info.spine) {
      const page = kept((n) => r.page(n))
      host.comic = { pages: info.pages ?? 0, pageUrl: (n) => page(n) }
      return host
    }
    const chapter = kept((path) => r.chapter(path))
    host.epub = {
      info: { spine: info.spine, toc: info.toc ?? [], words: info.words ?? [], language: info.language ?? '' },
      chapterUrl: (path) => chapter(path),
      async chapterHtml(path) {
        // An address that ran out is asked for again, once.
        for (let again = false; ; again = true) {
          const res = await get(await chapter(path, again)).catch(() => null)
          if (res?.ok) return res.text()
          if (again) throw new Error(`HTTP ${res?.status ?? 'unreachable'}`)
        }
      },
      search: async (q) => (await r.search(q)).hits,
    }
  } catch (e) {
    const { code, status, fix } = /** @type {any} */ (e)?.problem ?? {}
    // Not this reader's book: there is nothing to show.
    if (code === 'WM4015' || code === 'WM4019') throw e
    host.failure = { message: /** @type {Error} */ (e).message, ...(code && { code }), ...(status && { status }), ...(fix && { fix }) }
  }
  return host
}
