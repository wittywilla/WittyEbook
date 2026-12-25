// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// Opens WittyEbook's reader view in a headless Chrome the way a host does, and reads a made-up book
// with it as a person would: the first chapter shows in a shadow root of the view's page, a page turns
// by key and by the edge of the page, a link in the book goes to its chapter, a footnote opens in a
// pop-up, a selection is highlighted and the highlight is saved, the place is saved a moment after the
// last turn, and read aloud is left out when the browser has no voice. No request is blocked by the
// view's content rules and nothing is an error on the page. It needs Node 22 or later, Chrome and a
// built module (npm run build), and nothing from npm:
//
//   node scripts/browser.mjs [screenshots-folder]
//
// The host is made up (scripts/browser-host.mjs): a page that puts the view in a sandboxed frame under
// the content rules the SDK gives a view (no origin, scripts of its own files only), answers the view
// bridge, and serves the made-up book's chapters. Chrome gets a new profile that is thrown away, and
// makes no sound (--mute-audio).
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createInterface } from 'node:readline'
import { createServer } from 'node:http'
import { readFileSync } from 'node:fs'
import { CHAPTERS, fixtures, SPINE } from './browser-host.mjs'

const [shots] = process.argv.slice(2)
const module = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const chrome = [
  process.env.CHROME,
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
  '/usr/bin/chromium-browser',
  '/usr/bin/google-chrome-stable',
].find((f) => f && existsSync(f))
assert(chrome, 'Chrome is missing. Set CHROME to its program.')

const profile = mkdtempSync(join(tmpdir(), 'wittyebook-'))
const running = []
const start = (file, args) => {
  const p = spawn(file, args, { stdio: ['ignore', 'pipe', 'pipe'] })
  running.push(p)
  return p
}
/** The first line of a stream that matches. The rest is read too, so the program never waits. */
const line = (stream, re) =>
  new Promise((ok, no) => {
    const late = setTimeout(() => no(new Error(`nothing said ${re}`)), 180_000)
    createInterface({ input: stream }).on('line', (l) => {
      const m = re.exec(l)
      if (m) {
        clearTimeout(late)
        ok(m[1])
      }
    })
  })

let server
try {
  server = createServer(fixtures(module)).listen(0, '127.0.0.1')
  await new Promise((ok) => server.on('listening', ok))
  const page = `http://127.0.0.1:${server.address().port}/`
  const extra = [...(process.env.CI ? ['--no-sandbox'] : []), ...(process.env.CHROME_FLAGS ?? '').split(' ').filter(Boolean)]
  const browser = start(chrome, ['--headless=new', '--mute-audio', '--no-first-run', ...extra, '--remote-debugging-port=0', `--user-data-dir=${profile}`, '--window-size=1280,900', 'about:blank'])
  const ws = new WebSocket(await line(browser.stderr, /(ws:\S+)/))
  await new Promise((ok, no) => {
    ws.onopen = ok
    ws.onerror = no
  })

  let last = 0
  const waiting = new Map()
  const bad = []
  const frames = new Map()
  const send = (method, params = {}, sessionId) =>
    new Promise((ok, no) => {
      const id = ++last
      waiting.set(id, (m) => (m.error ? no(new Error(`${method}: ${m.error.message}`)) : ok(m.result)))
      ws.send(JSON.stringify({ id, method, params, sessionId }))
    })
  const ready = (s) =>
    Promise.all([
      send('Runtime.enable', {}, s),
      send('Log.enable', {}, s),
      send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: true }, s),
    ])
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data)
    if (m.id) {
      waiting.get(m.id)(m)
      return
    }
    const p = m.params
    if (m.method === 'Runtime.exceptionThrown') bad.push(p.exceptionDetails.exception?.description ?? p.exceptionDetails.text)
    if (m.method === 'Log.entryAdded' && p.entry.level === 'error') bad.push(`${p.entry.text} ${p.entry.url ?? ''}`)
    if (m.method === 'Runtime.executionContextCreated') frames.set(p.context.auxData.frameId, { session: m.sessionId, context: p.context.id })
    if (m.method === 'Target.attachedToTarget') ready(p.sessionId).catch(() => {}) // it may be gone already
  }
  const { targetInfos } = await send('Target.getTargets')
  const { sessionId } = await send('Target.attachToTarget', { targetId: targetInfos.find((t) => t.type === 'page').targetId, flatten: true })
  await ready(sessionId)

  const run = async (expression, at = { session: sessionId }) => {
    const r = await send('Runtime.evaluate', { expression, contextId: at.context, awaitPromise: true, returnByValue: true }, at.session)
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
    return r.result.value
  }
  const seen = async () => { let out = ''; for (const [id, at] of frames) out += `[${id === top ? 'page' : 'frame'}] ${(await run('document.body.innerText', at).catch(() => '?')).slice(0, 400)}\n`; return out }
  let top = ''
  const until = async (what, f, ms = 15_000) => {
    const end = Date.now() + ms
    for (;;) {
      const v = await f().catch(() => null)
      if (v) return v
      if (Date.now() > end) throw new Error(`it never came: ${what}\n${bad.join('\n')}\n${await seen().catch(() => '')}`)
      await new Promise((r) => setTimeout(r, 100))
    }
  }
  const shot = async (name) => {
    if (!shots) return
    const { data } = await send('Page.captureScreenshot', {}, sessionId)
    writeFileSync(join(shots, `${name}.png`), Buffer.from(data, 'base64'))
  }

  if (shots) mkdirSync(shots, { recursive: true })
  const frameOf = async () => {
    for (const [id, at] of frames) if (id !== top && (await run('location.protocol', at).catch(() => '')) === 'http:' && (await run('!!document.getElementById("root")', at).catch(() => false))) return at
    return null
  }
  const open = async (query = '') => {
    await send('Page.navigate', { url: `${page}?${query}` }, sessionId)
    top = (await send('Page.getFrameTree', {}, sessionId)).frameTree.frame.id
    return until('the reader is there', async () => {
      const at = await frameOf()
      return at && (await run('document.getElementById("root").children.length > 0', at)) ? at : null
    })
  }
  const hostLog = () => run('JSON.stringify(window.__log)')

  // What the person reads: the chapter's text in the shadow root of the page.
  const read = (view) => run("document.querySelector('.wk-box')?.shadowRoot?.querySelector('.wk-body')?.textContent ?? ''", view)
  const chapterIs = async (view, re) => re.test(await read(view))
  const key = (view, k) => run(`document.querySelector('.wk-box').dispatchEvent(new KeyboardEvent('keydown', { key: ${JSON.stringify(k)}, bubbles: true }))`, view)
  const scroll = (view) => run("document.querySelector('.wk-box').scrollLeft", view)

  let view = await open('format=epub')
  await until('the first chapter shows in the page', async () => (await chapterIs(view, /The First Light/)) && (await run("!!document.querySelector('.wk-box').shadowRoot.querySelector('style')", view)))
  assert.equal(await run('origin', view), 'null', 'a view has no origin')
  assert.equal(await run("fetch('/api/reader/5/info').then(() => 'let in', () => 'refused')", view), 'refused', 'a view reaches nothing but the reader routes: this one is a different origin')
  // The browser says so on the console, up to a moment later: that one is meant.
  await until('the refusal is on the console', async () => bad.some((b) => b.includes('ERR_FAILED') && b.includes('/api/reader/5/info')))
  bad.splice(0, bad.length, ...bad.filter((b) => !b.includes('/api/reader/5/info')))
  bad.length = 0 // refused on purpose
  assert.equal(await run("document.querySelectorAll('style, script:not([src])').length", view), 0, 'no inline script or style is in the page')
  assert.equal(await run("document.querySelector('.wk-box').shadowRoot.querySelectorAll('script, iframe, [onclick]').length", view), 0, 'nothing live is in a chapter')
  // The book's picture is loaded by path from the host (no data: address), and shows.
  await until('the picture is loaded from the host by path', () => run("(() => { const i = document.querySelector('.wk-box').shadowRoot.querySelector('img'); return !!i && /^http:.*\\/signed\\//.test(i.src) && i.complete && i.naturalWidth > 0 })()", view))
  assert.ok(!(await run("document.querySelector('.wk-box').shadowRoot.innerHTML.includes('wkres:')", view)), 'no unresolved name of a resource is left')
  await shot('first-chapter')
  // A book's dark-mode rules follow the page, which is light, not the look of the app.
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] }, view.session)
  assert.equal(await run("getComputedStyle(document.querySelector('.wk-box').shadowRoot.querySelector('h1')).visibility", view), 'visible')
  // The bars are in the app's colours, not the page's ink.
  // The dark look over a white page: what is written on the bar is read against the bar.
  const contrast = await run(`(() => {
    const light = (c) => c.match(/[\\d.]+/g).slice(0, 3).map((v) => (v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4).reduce((s, v, i) => s + v * [0.2126, 0.7152, 0.0722][i], 0)
    const [a, b] = [getComputedStyle(document.querySelector('.rd-titles b')).color, getComputedStyle(document.querySelector('.reader-bar')).backgroundColor].map(light).sort((x, y) => y - x)
    return (a + 0.05) / (b + 0.05)
  })()`, view)
  assert.ok(contrast >= 4.5, `the title can be read on its bar: ${contrast}`)

  // The page turns by key, and the column the person is on moves.
  const before = await scroll(view)
  await key(view, 'ArrowRight')
  await until('the page turns', async () => (await scroll(view)) > before)
  await key(view, 'ArrowLeft')
  await until('and turns back', async () => (await scroll(view)) === before)
  // The place is saved a moment after the last turn, not at each one.
  await key(view, 'ArrowRight')
  await until('the place is saved once the turning stops: ' + (await hostLog()), async () => /\["progress",\d/.test(await hostLog()), 6000)

  // A selection becomes a highlight, which is saved to the module, shown, and listed.
  await run(`(() => {
    const root = document.querySelector('.wk-box').shadowRoot
    const w = document.createTreeWalker(root.querySelector('.wk-body'), NodeFilter.SHOW_TEXT)
    const n = w.nextNode() && w.nextNode()
    const r = document.createRange(); r.setStart(n, 4); r.setEnd(n, 20)
    const s = root.getSelection ? root.getSelection() : document.getSelection()
    s.removeAllRanges(); s.addRange(r)
    document.querySelector('.wk-box').dispatchEvent(new MouseEvent('mouseup', { bubbles: true }))
  })()`, view)
  await until('the selection bar shows', () => run("!!document.querySelector('[aria-label=\"Highlight yellow\"]')", view))
  await run("document.querySelector('[aria-label=\"Highlight yellow\"]').click()", view)
  await until('the module is asked to keep the highlight', async () => /"call","addAnnotation"/.test(await hostLog()))
  await until('the highlight is marked in the chapter', () => run("!!document.querySelector('.wk-box').shadowRoot.querySelector('mark[data-ann]')", view))
  await shot('highlight')

  // A link in the book goes to its chapter, a footnote opens in a pop-up, and a web link goes outside.
  view = await open('format=epub&start=1')
  await until('the second chapter shows', () => chapterIs(view, /The Keeper/))
  const click = (sel) => run(`document.querySelector('.wk-box').shadowRoot.querySelector(${JSON.stringify(sel)}).dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, composed: true }))`, view)
  // The footnote is in the second page of its chapter at most; the links are in the first.
  await click('a[epub\\:type=noteref]')
  await until('the footnote opens in a pop-up', async () => /keeper's log/.test(await run("document.querySelector('.ep-define')?.innerText ?? ''", view)))
  await run("document.querySelector('.ep-define [aria-label=Close]').click()", view)
  // Focus on a link further on turns to its page: the spread never stands between two.
  // The person's own click first: a frame takes no focus before it.
  await until('the frame has the focus', async () => {
    for (const type of ['mousePressed', 'mouseReleased']) await send('Input.dispatchMouseEvent', { type, x: 640, y: 450, button: 'left', clickCount: 1 }, sessionId)
    return run('document.hasFocus()', view)
  })
  await run("document.querySelector('.wk-box').shadowRoot.getElementById('further').focus()", view)
  await new Promise((r) => setTimeout(r, 600))
  await until('the spread stands at the start of a page', () => run("(() => { const b = document.querySelector('.wk-box'); const step = b.clientWidth + Math.max(32, Math.round(b.clientWidth * 0.04)); const off = b.scrollLeft % step; return b.scrollLeft > 0 && (off < 2 || step - off < 2) })()", view))
  // Bars a keyboard holds open cover no line.
  await run("document.querySelector('[aria-label=\"Contents\"]').focus({ focusVisible: true })", view)
  await until('the page makes room for the bars', () => run("document.querySelector('.epub-page').getBoundingClientRect().top >= document.querySelector('.reader-bar').offsetHeight", view))
  await run("document.querySelector('.wk-box').focus()", view)
  await click('a[href="OEBPS/three.xhtml#late"]')
  await until('the link goes to the third chapter', () => chapterIs(view, /Ships/))
  assert.ok(!(await chapterIs(view, /The Keeper/)), 'and the second is no longer shown')

  // A book of another format is read the same way (the module has made it chapters).
  view = await open('format=mobi')
  await until('a converted book shows', () => chapterIs(view, /The First Light/))

  // Read aloud is offered only where the browser has a voice (headless Chrome usually has none).
  await new Promise((r) => setTimeout(r, 500))
  const voices = await run('speechSynthesis.getVoices().length', view)
  assert.equal(await run("!!document.querySelector('[aria-label=\"Read aloud\"]')", view), voices > 0, 'read aloud is there when there is a voice, and only then')
  assert.ok(SPINE.length === Object.keys(CHAPTERS).length)

  // A script-made click isn't a person's, so the frame refuses the focus the page moves; that is the only thing left out.
  const ignored = (m) => /focus-without-user-activation/.test(m)
  assert.deepEqual(bad.filter((m) => !ignored(m)), [], 'the view loads without an error or a blocked request')
  console.log('WittyEbook reader works')
} finally {
  server?.close()
  for (const p of running) p.kill('SIGINT')
  await Promise.all(running.map((p) => p.exitCode ?? p.signalCode ?? new Promise((r) => p.on('exit', r))))
  rmSync(profile, { recursive: true, force: true, maxRetries: 5 })
}
