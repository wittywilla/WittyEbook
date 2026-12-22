// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// The view bridge: how a module's page talks to the app around it. The page holds no token. It
// asks, and the host makes the call as the person looking at it.

/**
 * What a reader shows about its book.
 * @typedef {{ title: string, author?: string, year?: number | null }} BookMeta
 */
/**
 * What a reader view is given in `witty.params` when the host opens it for an item.
 * @typedef {{ item: string, format: string, reading?: 'ltr' | 'rtl' | 'webtoon', start: number, key: string, book: BookMeta }} ReaderParams
 */
/** @typedef {{ chapter: number, snippet: string, quote: string, prefix: string }} SearchHit */
/** @typedef {{ pages?: number, spine?: string[], toc?: { title: string, href: string }[], words?: number[], language?: string }} ReaderInfo */

/**
 * The design tokens of the look, which every host gives: colours as CSS colour strings, `radius` in
 * pixels and `font` as a font-family.
 * @typedef {{ surface: string, surfaceRaised: string, text: string, textMuted: string, accent: string, onAccent: string, border: string, field: string, danger: string, focus: string, radius: number, font: string }} ThemeTokens
 */
/** @typedef {{ mode: 'light' | 'dark', tokens: ThemeTokens }} Theme */
/** @typedef {{ id: string, name: string, profile?: string, admin: boolean }} Person */
/** What a view or page is opened with: at most 4 KB written out. @typedef {Record<string, string | number | boolean>} ViewParams */
/** What the player is asked to do while the view is the active player. @typedef {{ action: 'play' | 'pause' | 'seek' | 'stop' | 'next' | 'previous' | 'volume', value?: number }} Control */

/** What `connect()` answers. @typedef {Awaited<ReturnType<typeof connect>>} Witty */

/** An error of a call, with the problem the host or module gave. */
export class WittyError extends Error {
  /** @param {{ message: string, data?: { status: number, code: string, title?: string, detail?: string, fix?: string } }} e */
  constructor(e) {
    super(e.message)
    this.name = 'WittyError'
    /** The whole problem the host or module gave, when there is one. @type {{ status: number, code: string, title?: string, detail?: string, fix?: string } | undefined} */
    this.problem = e.data
  }
}

const MAX_SAVE = 64 * 1024 * 1024
const MAX_STORAGE_VALUE = 64 * 1024
const MAX_PARAMS = 4096
const utf8 = (v) => new TextEncoder().encode(JSON.stringify(v) ?? '').length
const refuse = (message) => Promise.reject(new WittyError({ message }))
const KEBAB = (k) => k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)

/**
 * Sets each design token as a CSS variable on `root`, in kebab-case: `--surface-raised`,
 * `--on-accent`, and `--radius` in pixels. `connect()` does it on hello and on `theme.changed`.
 * @param {Partial<ThemeTokens> | undefined} tokens
 * @param {{ setProperty(name: string, value: string): void } | undefined} style defaults to `:root`'s
 */
export function applyTokens(tokens, style = globalThis.document?.documentElement?.style) {
  if (!style || !tokens) return
  for (const [k, v] of Object.entries(tokens)) style.setProperty(`--${KEBAB(k)}`, k === 'radius' ? `${v}px` : String(v))
}

/** The params of a navigate or cast, or what is wrong with them. */
function badParams(params) {
  if (params === undefined) return null
  if (params === null || typeof params !== 'object' || Array.isArray(params)) return 'params is an object'
  if (!Object.values(params).every((v) => ['string', 'number', 'boolean'].includes(typeof v))) return 'params has text, numbers and true or false only'
  return utf8(params) > MAX_PARAMS ? 'params is more than 4 KB' : null
}

/**
 * Connects to the host. It fails after `timeout` milliseconds, which is what happens when the page
 * isn't in a host's frame.
 */
/** The keys a view hands back to the app when it doesn't use them. */
const HANDED_BACK = new Set(['Escape', 'GoBack', 'BrowserBack', 'MediaPlayPause', 'MediaPlay', 'MediaPause', 'MediaStop', 'MediaTrackNext', 'MediaTrackPrevious', 'MediaRewind', 'MediaFastForward'])

export async function connect({ timeout = 10000 } = {}) {
  const port = await new Promise((resolve, reject) => {
    const late = setTimeout(() => {
      removeEventListener('message', heard)
      reject(new WittyError({ message: "No host answered. Open this page with: witty dev" }))
    }, timeout)
    const heard = (e) => {
      if (e.source !== parent || e.data?.witty !== 7 || !e.ports[0]) return
      clearTimeout(late)
      removeEventListener('message', heard)
      resolve(e.ports[0])
    }
    addEventListener('message', heard)
  })

  let last = 0
  const waiting = new Map()
  const listeners = new Map()
  /** Asks the listeners of a host request (back, control): true if any of them handled it. */
  const handled = async (method, params) => {
    let yes = false
    for (const f of [...(listeners.get(method) ?? [])]) {
      try {
        if ((await f(params)) === true) yes = true
      } catch {
        /* a listener that throws didn't handle it */
      }
    }
    return yes
  }
  port.onmessage = ({ data: m }) => {
    if (m?.jsonrpc !== '2.0') return
    if (m.method) {
      if (Number.isInteger(m.id)) handled(m.method, m.params).then((result) => port.postMessage({ jsonrpc: '2.0', id: m.id, result }))
      else {
        if (m.method === 'theme.changed') applyTokens(m.params?.tokens)
        for (const f of listeners.get(m.method) ?? []) f(m.params)
      }
      return
    }
    const w = waiting.get(m.id)
    if (!waiting.delete(m.id)) return
    if (m.error) w.reject(new WittyError(m.error))
    else w.resolve(m.result)
  }
  const ask = (method, params, transfer = []) =>
    new Promise((resolve, reject) => {
      const id = ++last
      waiting.set(id, { resolve, reject })
      port.postMessage({ jsonrpc: '2.0', id, method, ...(params && { params }) }, transfer)
    })

  const hello = await ask('hello')
  applyTokens(hello.theme?.tokens)
  // A key the view didn't use goes back to the app: Escape and Back are the app's Back, and the
  // media keys its player's. The view keeps a key by calling preventDefault on its keydown; this
  // looks after every handler of the page has had it.
  addEventListener('keydown', (e) => {
    if (!HANDED_BACK.has(e.key) || e.repeat) return
    setTimeout(() => e.defaultPrevented || ask('key', { key: e.key }).catch(() => {}), 0)
  })
  return {
    /**
     * Who is looking (`person`: `{ id, name, profile?, admin }`), in which language and theme, and
     * what opened the view. `device` is what it runs on: "tv", "phone", "tablet", "desktop" or
     * "web"; "tv" means the app runs as the 10-foot UI, which a remote's keys drive, so draw big
     * targets and move focus with the arrow keys. A view opened by an `extends.actions` entry that runs it is given
     * `params.item` (for `on: "item"`) or `params.library` (`on: "library"`).
     * @type {{ api: string, module: string, view: string, person: Person, device: 'tv' | 'phone' | 'tablet' | 'desktop' | 'web', platform?: string, theme: Theme, locale: string, params?: Record<string, unknown> }}
     */
    hello,
    /**
     * What the page that placed the view gave it, such as `{ library: "12" }`: an object of at
     * most 16 KB, empty when nothing was given.
     * @type {Record<string, unknown>}
     */
    params: hello.params ?? {},
    /**
     * Calls one of the module's own routes, by its operationId. `body` is JSON, or, for a route
     * whose request body is `application/octet-stream`, an `ArrayBuffer` (which is transferred,
     * so the view no longer has it) or a `Blob`. The host streams the bytes to the module and
     * refuses more than the route's `x-witty-max-body` (1 MB when it says none, at most 4 GB).
     * The answer is the route's JSON, or an `ArrayBuffer` when its response content type is
     * `image/*`, `audio/*`, `video/*` or `application/octet-stream`: show it with
     * `URL.createObjectURL(new Blob([buffer], { type }))`, which the view's `img-src` and
     * `media-src` allow (`blob:`).
     * @returns {Promise<any>}
     */
    call: (operation, { path, query, body } = {}) =>
      ask(
        'call',
        { operation, ...(path && { path }), ...(query && { query }), ...(body !== undefined && { body }) },
        body instanceof ArrayBuffer ? [body] : [],
      ),
    /**
     * Opens another view of this module (`{ view, params? }`) or a page of the app (`{ page, params? }`,
     * an SDUI page id). Exactly one of `view` and `page`; `params` is an object of text, numbers
     * and true or false, at most 4 KB, which the view has as `witty.params`.
     * @param {{ view: string, params?: ViewParams } | { page: string, params?: ViewParams }} to
     */
    navigate: (to) => {
      const both = to && 'view' in to && 'page' in to
      if (!to || both || !('view' in to || 'page' in to)) return refuse('navigate takes exactly one of view and page')
      const bad = badParams(to.params)
      return bad ? refuse(bad) : ask('navigate', to)
    },
    /**
     * Hands playback to the app's own player: `{ item }` or `{ stream }` (an http or https address),
     * exactly one; `at` is the seconds to begin at, and `mini: true` starts the player's corner mode.
     * @param {{ item: string, at?: number, mini?: boolean } | { stream: string, at?: number, mini?: boolean }} what
     */
    play: (what) => {
      if (!what || ('item' in what) === ('stream' in what)) return refuse('play takes exactly one of item and stream')
      return ask('play', what)
    },
    /**
     * Opens the host's device picker to cast an item, a view of this module (with `params`), or
     * what is playing. Answers `{ device: { id, name } }`, or `{ cancelled: true }` when the
     * person picked none or the host has no device to offer.
     * @param {{ item?: string, view?: string, params?: ViewParams }} [what]
     * @returns {Promise<{ device: { id: string, name: string } } | { cancelled: true }>}
     */
    cast: (what = {}) => {
      if (what.item !== undefined && what.view !== undefined) return refuse('cast takes an item or a view, not both')
      const bad = badParams(what.params)
      return bad ? refuse(bad) : ask('cast', what)
    },
    /**
     * What the module keeps for this person: JSON by key, shared by all the module's views, and
     * kept by the server, so it follows the person to each device. A key is 1 to 128 characters, a
     * value at most 64 KB written out as JSON, and everything together at most 1 MB for each
     * person; going over is refused with code WM4021 and changes nothing.
     */
    storage: {
      /** @param {string} key @returns {Promise<any>} the value, or undefined when it isn't kept */
      get: async (key) => (await ask('storage.get', { key })).value,
      /** @param {string} key @param {unknown} value any JSON, at most 64 KB @returns {Promise<{}>} */
      set: (key, value) => (utf8(value) > MAX_STORAGE_VALUE ? refuse('The value is more than 64 KB') : ask('storage.set', { key, value: value ?? null })),
      /** @param {string} key @returns {Promise<{}>} */
      remove: (key) => ask('storage.remove', { key }),
      /** @returns {Promise<string[]>} */
      keys: async () => (await ask('storage.keys')).keys,
    },
    /**
     * The module's settings that each person sets for themselves (`x-witty-scope: person` in
     * settings.json). `witty.on('settings', fn)` hears `{ values }` when they change.
     */
    settings: {
      /** The person's values, with the defaults where they set nothing. @returns {Promise<{ values: Record<string, unknown> }>} */
      get: () => ask('settings.get'),
      /**
       * Keeps values. Only keys that are for each person, and values that fit settings.json: any
       * other key is refused (code WM3002) and nothing is kept. Answers what the person has now.
       * @param {Record<string, unknown>} values
       * @returns {Promise<{ values: Record<string, unknown> }>}
       */
      save: (values) => ask('settings.save', { values }),
    },
    /** Shows a short message in the app. */
    notify: (text, tone = 'info') => ask('notify', { text: String(text).slice(0, 200), tone }),
    /**
     * The address of an item's picture, to use as an image's `src`: `{ url }`. It works for at
     * most 10 minutes, for this person only, and only if they may see the item; ask again when
     * it has run out. `kind` is "poster" (the default), "backdrop", "logo" or "thumbnail", and `width` at
     * most 4096. `kind: 'motion'` is the item's motion clip (a live photo's video), to use as a
     * `<video>`'s `src` (`width` is ignored); an item with no clip is answered with an error
     * (code WM4008), so a view can leave its Live button out.
     * @param {string} item
     * @param {{ kind?: 'poster' | 'backdrop' | 'logo' | 'thumbnail' | 'motion', width?: number }} [opts]
     * @returns {Promise<{ url: string }>}
     */
    image: (item, { kind, width } = {}) =>
      ask('image', { item, ...(kind && { kind }), ...(width !== undefined && { width: Math.min(4096, Math.max(1, Math.round(width))) }) }),
    /**
     * The addresses of many items' pictures at once, for a grid: one call for a screenful of
     * tiles, at most 200 items. Each entry is `{ item, url }`, or `{ item, error: { code, message } }`
     * for an item that can't be shown; one item's error doesn't fail the rest. `kind` and `width`
     * are as for `image`, without motion.
     * @param {string[]} items
     * @param {{ kind?: 'poster' | 'backdrop' | 'logo' | 'thumbnail', width?: number }} [opts]
     * @returns {Promise<{ images: Array<{ item: string, url?: string, error?: { code: string, message: string } }> }>}
     */
    images: (items, { kind, width } = {}) =>
      ask('images', { items: [...new Set(items)].slice(0, 200), ...(kind && { kind }), ...(width !== undefined && { width: Math.min(4096, Math.max(1, Math.round(width))) }) }),
    /**
     * Opens the host's own chooser for a picture, where the person searches, uploads or chooses
     * none. Answers `{ ref }` for a logo of the host, `{ none: true }` when they chose none, or
     * `null` when they cancelled. `kind` is only "logo" for now, and `query` (at most 100
     * characters) is what the search starts with.
     * @param {{ kind: 'logo', query?: string }} opts
     * @returns {Promise<{ ref: string } | { none: true } | null>}
     */
    pickImage: ({ kind, query }) => ask('pickImage', { kind, ...(query !== undefined && { query }) }),
    /** Asks for a height, for a view inside another page. */
    resize: (height) => ask('resize', { height: Math.round(height) }),
    /**
     * Closes the view. A view that gives something (`views.<name>.gives` in the manifest) says
     * what it gave as `result`: any JSON, at most 64 KB written out, which the host hands to
     * whoever opened the view. A view that gives `"folders"` closes with `{ folders: [paths] }`.
     * @param {unknown} [result]
     */
    close: (result) => {
      if (result === undefined) return ask('close')
      if (new TextEncoder().encode(JSON.stringify(result) ?? '').length > 65536) return Promise.reject(new WittyError({ message: 'The result is more than 64 KB' }))
      return ask('close', { result })
    },
    /**
     * Saves a file for the person looking. A view's frame can't download anything itself, so the
     * host does: it asks the person where to put the file, or downloads it under this name. The
     * file is either `data` the view hands over (a CSV, an image, an export: text, an
     * `ArrayBuffer`, which is transferred, or a `Blob`, at most 64 MB, text as UTF-8), or what a
     * GET route of the module's own answers (`operationId`, with `path` and `query`), which the
     * host streams to disk with no size cap. Give `data` or `operationId`, not both. Answers
     * `{ saved }`, which is false when the person said no.
     * @param {{ name: string, type: string, data: string | ArrayBuffer | Blob, operationId?: never, path?: never, query?: never } | { name: string, type: string, operationId: string, path?: Record<string, string | number>, query?: Record<string, string | number | boolean>, data?: never }} file `name` has no folder and is at most 120 characters; `type` is a media type such as "text/csv; charset=utf-8"
     * @returns {Promise<{ saved: boolean }>}
     */
    save: ({ name, type, data, operationId, path, query }) => {
      if (operationId !== undefined) {
        if (data !== undefined) return refuse('save takes data or operationId, not both')
        return ask('save', { name, type, operationId, ...(path && { path }), ...(query && { query }) })
      }
      if (path !== undefined || query !== undefined) return refuse('path and query go with operationId')
      const size = typeof data === 'string' ? new TextEncoder().encode(data).length : (data?.byteLength ?? data?.size)
      if (!(typeof data === 'string' || data instanceof ArrayBuffer || (typeof Blob !== 'undefined' && data instanceof Blob))) return refuse('data is text, an ArrayBuffer or a Blob')
      if (size > MAX_SAVE) return refuse('The file is more than 64 MB')
      return ask('save', { name, type, data }, data instanceof ArrayBuffer ? [data] : [])
    },
    /**
     * Puts text on the person's clipboard, at most 1 MiB (more is refused). Never use
     * `navigator.clipboard` in a view: the app does it where it can, and otherwise shows its own
     * "Press Ctrl+C to copy" with the text selected, so every app behaves the same.
     * @param {{ text: string }} what
     * @returns {Promise<{ copied: boolean }>} `copied` is false when the person was left to copy it
     */
    copy: ({ text }) => {
      if (typeof text !== 'string') return refuse('text is a string')
      if (new TextEncoder().encode(text).length > 1024 * 1024) return refuse('The text is more than 1 MiB')
      return ask('copy', { text })
    },
    /**
     * Opens a link outside the app, in the system browser or mail app, under the host's link
     * rules. Only `http:`, `https:` and `mailto:` addresses, at most 2 KiB (anything else is refused).
     * @param {{ url: string }} what
     * @returns {Promise<{ opened: boolean }>} `opened` is false when the host's link rules refuse the link
     */
    open: ({ url }) => {
      if (typeof url !== 'string' || url.length > 2048 || !/^(https?:\/\/|mailto:)\S+$/.test(url)) return refuse('url is an http:, https: or mailto: address of at most 2 KiB')
      return ask('open', { url })
    },
    /**
     * Opens a WebSocket to one of the module's own routes that says `x-witty-socket`, as the
     * person looking, and returns the browser's `WebSocket`. The host passes the messages both
     * ways to the module's process. A message is at most 1 MB, a host closes a socket that is
     * quiet for 30 seconds (the browser answers pings by itself), and a module has at most 64
     * open. Set `ws.binaryType = 'arraybuffer'` to read bytes without a Blob.
     * @param {string} operation the route's operationId
     * @param {{ path?: Record<string, string | number>, query?: Record<string, string | number | boolean> }} [opts]
     * @returns {Promise<WebSocket>}
     */
    socket: async (operation, { path, query } = {}) => {
      const { url } = await ask('socket', { operationId: operation, ...(path && { path }), ...(query && { query }) })
      return new WebSocket(url)
    },
    /**
     * Asks for an address to play audio or video from: a GET route of the module's own that
     * streams it and answers a `Range` as a file does, so seeking works. The address is signed
     * for this person and works for about 10 minutes; the host passes the request, with its Range,
     * to the module and the answer back as it comes. Use it as an `<audio>` or `<video>` `src`
     * (or an image's); ask again when it has run out.
     * @param {string} operation the route's operationId
     * @param {{ path?: Record<string, string | number>, query?: Record<string, string | number | boolean> }} [opts]
     * @returns {Promise<string>} the address
     */
    media: async (operation, { path, query } = {}) => {
      const { url } = await ask('media', { operationId: operation, ...(path && { path }), ...(query && { query }) })
      return url
    },
    /**
     * The calls of a reader view, one the host opened for a book (named in `extends.readers`; see
     * `witty.params`: `{ item, format, reading?, start, key, book }`). They are about that book
     * only, and a view that isn't a reader, or a book its entry doesn't claim, is answered with an
     * error (code WM4015 or WM4019). Addresses are short-lived and for one page, chapter or file:
     * ask again when one has run out. Notes, bookmarks, reader settings and a dictionary are the
     * module's own: its routes, called with `witty.call`.
     */
    reader: {
      /** What the book has: a comic's `pages`; an EPUB's `spine` (the paths `chapter` takes), `toc` and `words` per chapter. @returns {Promise<ReaderInfo>} */
      info: () => ask('reader.info'),
      /**
       * A comic page's picture, counting from 0: `{ url }` for an `<img>`, good for 10 minutes.
       * @param {number} n
       * @returns {Promise<{ url: string }>}
       */
      page: (n) => ask('reader.page', { n }),
      /**
       * The book's file: `{ url, size }`. `fetch` or pdf.js reads it, with range requests, for an
       * hour. Only addresses of the host are in the view's `connect-src`.
       * @returns {Promise<{ url: string, size: number }>}
       */
      file: () => ask('reader.file'),
      /**
       * An EPUB chapter's HTML, which the host has made safe (no script, no frames, no handlers),
       * by its path in `info().spine`: `{ url }`, good for 10 minutes. `fetch` the text and put it in the view's own
       * document, in a shadow root: a nested frame, even from `srcdoc`, is another origin the view can't read into.
       * @param {string} path
       * @returns {Promise<{ url: string }>}
       */
      chapter: (path) => ask('reader.chapter', { path }),
      /**
       * Finds text in an EPUB, at most 200 hits.
       * @param {string} q
       * @returns {Promise<{ hits: SearchHit[] }>}
       */
      search: (q) => ask('reader.search', { q }),
      /**
       * Saves where the person is: the chapter or page plus how far into it as a fraction (it is
       * `params.start` next time), and how many there are. The host keeps every call, so the view
       * debounces.
       * @param {number} position
       * @param {number} total
       * @returns {Promise<{}>}
       */
      progress: (position, total) => ask('reader.progress', { position, total }),
      /**
       * A line for the host's log about the reader. `message` is at most 200 characters (longer is
       * cut) and fixed text, such as "a chapter could not be loaded": never anything from the book,
       * and never an address, which has a ticket in it.
       * @param {'error' | 'warn' | 'info'} level
       * @param {string} message
       * @param {{ stack?: string, page?: string }} [detail]
       * @returns {Promise<{}>}
       */
      report: (level, message, detail) =>
        ask('reader.report', { level, message: String(message).slice(0, 200) || '-', ...(detail && { detail: { ...(detail.stack !== undefined && { stack: String(detail.stack).slice(0, 2000) }), ...(detail.page !== undefined && { page: String(detail.page).slice(0, 64) }) } }) }),
    },
    /**
     * Hears what the host says. `theme.changed`, `visibility`, `settings` (`{ values }`) and
     * `message` are told. `back` (the person went back) and `control` (`{ action, value? }`:
     * play, pause, seek, stop, next, previous or volume, while the view is the active player) are
     * asked: return `true` (or a promise of it) when the view handled it, and the host does
     * nothing more; anything else and the host does it itself. Returns a function that stops it.
     * @param {'theme.changed' | 'visibility' | 'settings' | 'message' | 'back' | 'control'} name
     * @param {(params: any) => unknown} f
     */
    on(name, f) {
      if (!listeners.has(name)) listeners.set(name, new Set())
      listeners.get(name).add(f)
      return () => listeners.get(name).delete(f)
    },
  }
}
