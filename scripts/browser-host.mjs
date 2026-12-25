// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The made-up host scripts/browser.mjs uses: serves a page that holds the reader view in a sandboxed frame
// and answers the view bridge, serves the built view under the content rules a host gives a view, and gives a
// made-up book (chapters of HTML as the module's sanitiser leaves them, drawn here; nobody's book is used) from
// the routes the module has. The Rust tests prove the routes themselves.
import { existsSync, readFileSync } from 'node:fs'
import { extname, join } from 'node:path'

const PARA = 'The lamp on the quiet shore burned all night, and the keeper wrote down every ship that passed by. '
const para = (n, tag = 'p') => `<${tag}>${PARA.repeat(n)}</${tag}>`

/** The made-up book: four chapters; the second has a footnote and a link to the third. */
export const SPINE = ['OEBPS/one.xhtml', 'OEBPS/two.xhtml', 'OEBPS/three.xhtml', 'OEBPS/four%20b.xhtml']
export const CHAPTERS = {
  [SPINE[0]]: `<style>@media (prefers-color-scheme: dark){h1{visibility:hidden}}</style><h1 id="start">The First Light</h1><p><img src="wkres:OEBPS/pic.png" alt="A dot" width="8" height="8"></p>${para(40)}${para(40)}${para(30)}`,
  [SPINE[1]]: `<h1>The Keeper</h1>${para(40)}<p id="back">Note<a href="#n1" epub:type="noteref" id="r1">1</a> and <a href="OEBPS/three.xhtml#late">on to the third</a>, or <a href="https://example.test/page">the web</a>.</p>${para(40)}<p><a href="#back" id="further">back to the note</a></p><aside id="n1" epub:type="footnote"><p>A note: the keeper's log.</p></aside>`,
  [SPINE[2]]: `<h1>Ships</h1>${para(30)}<p id="late">Late in the night ${PARA.repeat(5)}</p>${para(30)}`,
  [SPINE[3]]: `<h1>The Last Page</h1>${para(30)}`,
}
export const INFO = {
  spine: SPINE,
  toc: [{ title: 'The First Light', href: SPINE[0] }, { title: 'The Keeper', href: SPINE[1] }, { title: 'Ships', href: SPINE[2] }, { title: 'The Last Page', href: SPINE[3] }],
  words: SPINE.map((s) => CHAPTERS[s].replace(/<[^>]+>/g, ' ').split(/\s+/).filter(Boolean).length),
  language: 'en',
}

// A picture of the book, as the module answers one by path: a 1 by 1 PNG.
const PIC = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64')

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css' }

const HOST_PAGE = `<!doctype html><meta charset="utf-8"><title>host</title>
<style>html,body,iframe{margin:0;width:100%;height:100%;border:0}</style>
<iframe id="v" sandbox="allow-scripts"></iframe>
<script src="/host.js"></script>`

// The view's bridge, answered the way the host does: hello gives the book's item, format and start; reader.*
// answer from the routes; `call` runs the module's person routes.
const HOST_JS = `
const frame = document.getElementById('v')
const q = new URLSearchParams(location.search)
window.__log = []
// The app's two looks, as its views are told them.
const LOOKS = {
  dark: { surface: '#0f1115', surfaceRaised: '#171a21', text: '#e8eaf0', textMuted: '#a9afbd', accent: '#7c5cff', onAccent: '#ffffff', border: '#2a2f3a', field: '#1f232c', danger: '#ff5c6c', focus: '#7c5cff', radius: 8, font: 'system-ui, sans-serif' },
  light: { surface: '#ffffff', surfaceRaised: '#f3f4f7', text: '#15171c', textMuted: '#4b5160', accent: '#5a3de0', onAccent: '#ffffff', border: '#d5d8e0', field: '#eceef3', danger: '#b00020', focus: '#5a3de0', radius: 8, font: 'system-ui, sans-serif' },
}
const params = { item: '5', format: q.get('format') || 'epub', key: 'k', book: { title: 'The Lamp Book', author: 'A. Maker' }, start: Number(q.get('start') || 0) }
const rpc = async (path, init) => { const r = await fetch(path, init); const j = await r.json().catch(() => ({})); if (!r.ok) throw { code: -32000, message: j.error || 'failed', data: { code: 'failed', status: r.status } }; return j }
const answers = {
  hello: () => ({ api: '7', module: 'wittyebook', view: 'read', params, person: { id: 1, name: 'Alex', admin: true }, device: 'web', platform: 'web', theme: { mode: q.get('look') || 'dark', tokens: LOOKS[q.get('look') || 'dark'] }, locale: q.get('locale') || 'en' }),
  'reader.info': () => rpc('/api/reader/5/info'),
  // As a host signs them: every address has a path of its own.
  'reader.chapter': (p) => ({ url: location.origin + '/api/reader/5/signed/' + btoa(unescape(encodeURIComponent(p.path))) }),
  'reader.search': (p) => rpc('/api/reader/5/search?q=' + encodeURIComponent(p.q)),
  'reader.progress': (p) => { window.__log.push(['progress', p.position, p.total]); return {} },
  'reader.report': (p) => { window.__log.push(['report', p.level, p.message]); return {} },
  call: (p) => { window.__log.push(['call', p.operation]); return rpc('/api/call', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(p) }) },
  notify: (p) => { window.__log.push(['notify', p.text]); return {} },
  resize: () => ({}),
  close: () => { window.__log.push(['close']); return {} },
}
frame.addEventListener('load', () => {
  const { port1, port2 } = new MessageChannel()
  port1.onmessage = async ({ data: m }) => {
    if (!m.method || m.id === undefined) return
    try { port1.postMessage({ jsonrpc: '2.0', id: m.id, result: await answers[m.method](m.params) }) }
    catch (e) { port1.postMessage({ jsonrpc: '2.0', id: m.id, error: e && e.message !== undefined ? e : { code: -32000, message: String(e) } }) }
  }
  frame.contentWindow.postMessage({ witty: 7 }, '*', [port2])
})
frame.src = '/view/read/index.html'
`

/** The request handler of the made-up host. */
export function fixtures(module) {
  const notes = []
  let settings = { layout: 'book' }
  let next = 1
  return (req, res) => {
    const url = new URL(req.url, 'http://x')
    const send = (code, type, body, extra = {}) => { res.writeHead(code, { 'content-type': type, 'cache-control': 'no-store', ...extra }); res.end(body) }
    const json = (o, code = 200) => send(code, 'application/json', JSON.stringify(o))
    if (url.pathname === '/favicon.ico') return send(204, 'text/plain', '')
    if (url.pathname === '/') return send(200, 'text/html', HOST_PAGE)
    if (url.pathname === '/host.js') return send(200, 'text/javascript', HOST_JS)
    if (url.pathname.startsWith('/view/')) {
      const [, , name, ...rest] = url.pathname.split('/')
      const file = join(module, 'web/dist', name, rest.join('/') || 'index.html')
      if (!existsSync(file)) return send(404, 'text/plain', 'no')
      const origin = `http://${req.headers.host}`
      // What a host gives a view: nothing, except its own files and this server's reader routes.
      const csp = `default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' ${origin}/api/ data: blob:; font-src 'self' data:; connect-src ${origin}/api/reader/; base-uri 'none'; form-action 'none'`
      return send(200, TYPES[extname(file)] || 'application/octet-stream', readFileSync(file), { 'content-security-policy': csp, 'access-control-allow-origin': '*' })
    }
    if (url.pathname === '/api/reader/5/info') return json(INFO)
    if (url.pathname.startsWith('/api/reader/5/signed/')) {
      const at = Buffer.from(url.pathname.slice('/api/reader/5/signed/'.length), 'base64').toString()
      if (at === 'OEBPS/pic.png') return send(200, 'image/png', PIC, { 'access-control-allow-origin': '*' })
      const html = CHAPTERS[at]
      return html ? send(200, 'text/html', html, { 'access-control-allow-origin': '*' }) : json({ error: 'no' }, 404)
    }
    if (url.pathname === '/api/reader/5/search') {
      const q = (url.searchParams.get('q') || '').toLowerCase()
      const hits = []
      SPINE.forEach((s, chapter) => { if (q && CHAPTERS[s].toLowerCase().includes(q)) hits.push({ chapter, snippet: `…${q}…`, quote: q, prefix: '' }) })
      return json({ hits })
    }
    if (url.pathname === '/api/call' && req.method === 'POST') {
      let body = ''
      req.on('data', (c) => (body += c))
      req.on('end', () => {
        const { operation, path = {}, body: b } = JSON.parse(body)
        if (operation === 'getPlace') return json({})
        if (operation === 'putPlace') return json({})
        if (operation === 'getReaderSettings') return json({ values: settings, define: false })
        if (operation === 'putReaderSettings') { settings = b.values; return json({}) }
        if (operation === 'listAnnotations') return json({ annotations: notes })
        if (operation === 'addAnnotation') { const a = { id: next++, created: 1, itemId: 5, note: '', color: '', ...b }; notes.push(a); return json({ annotation: a }, 201) }
        if (operation === 'updateAnnotation') { Object.assign(notes.find((n) => String(n.id) === path.id) ?? {}, b); return json({}) }
        if (operation === 'removeAnnotation') { const i = notes.findIndex((n) => String(n.id) === path.id); if (i >= 0) notes.splice(i, 1); return json({}) }
        return json({ error: 'unknown' }, 404)
      })
      return
    }
    send(404, 'text/plain', 'no')
  }
}
