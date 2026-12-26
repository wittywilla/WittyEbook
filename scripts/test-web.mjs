// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// WittyEbook's page, checked without a browser (scripts/browser.mjs drives one):
//  - witty.json's view is the one the build makes, in the folder it names, and that folder holds a page that
//    runs under a view's strict content rules: one module script, one stylesheet, no inline script or
//    style, and nothing loaded from outside;
//  - every route the reader calls is one api.json documents, and the host's four are the host's;
//  - witty.json names every format and file ending the module reads, and the settings page's rows are
//    the ones the reader draws;
//  - screens.json has something for everyone, only icons of the catalogue, and nothing of the 0.9 files is left.
//    `witty screens check` checks it against the schema when WITTY_SCREENS names a witty program that has it.
import { execFileSync } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildViews, views } from './build.mjs'

const root = resolve(fileURLToPath(new URL('..', import.meta.url)))
const json = (f) => JSON.parse(readFileSync(join(root, f), 'utf8'))
const manifest = json('witty.json')
const screens = json('screens.json')
const api = json('api.json')
const settings = json('settings.json')

test('witty.json declares the view the build makes, and the page holds nothing a view may not load', async () => {
  assert.deepEqual(Object.keys(manifest.views).sort(), Object.keys(views).sort())
  const out = mkdtempSync(join(tmpdir(), 'wittyebook-'))
  try {
    await buildViews(out)
    for (const [name, v] of Object.entries(manifest.views)) {
      assert.equal(v.root, `web/dist/${name}`, `${name}'s root is where the build writes it`)
      assert.equal(v.title, views[name].title)
      assert.equal(v.fallback, false, 'a reader draws nothing on a TV that has no web views')
      assert.ok(v.features.includes('clipboard-write'), 'the reader copies a citation')
      assert.deepEqual(readdirSync(join(out, name)).sort(), ['app.css', 'app.js', 'index.html'])
      const html = readFileSync(join(out, name, 'index.html'), 'utf8')
      assert.deepEqual([...html.matchAll(/<script\b[^>]*>/g)].map((m) => m[0]), ['<script type="module" src="./app.js">'], `${name}: one module script`)
      assert.ok(!/<script[^>]*>\s*[^<\s]/.test(html), `${name}: no inline script`)
      assert.ok(!/<style|\sstyle=|\son\w+=/i.test(html), `${name}: no inline style or handler`)
      assert.ok(!/(?:src|href)=["']?(?:https?:)?\/\//.test(html), `${name}: nothing from outside`)
      assert.ok(!/url\(\s*["']?(?:https?:)?\/\//.test(readFileSync(join(out, name, 'app.css'), 'utf8')), `${name}: the stylesheet loads nothing from outside`)
    }
  } finally {
    rmSync(out, { recursive: true, force: true })
  }
})

test('every route the reader calls is one api.json documents; the host\'s four are the host\'s and the rest the person\'s', () => {
  const documented = new Map()
  for (const [path, item] of Object.entries(api.paths)) for (const op of Object.values(item)) documented.set(op.operationId, { path, op })
  // The operation ids the pinned WittyInk kit calls (its `OP`), which are the person routes of every reader module.
  const kit = readFileSync(join(root, 'node_modules/@wittywilla/wittyink/kit/host.ts'), 'utf8')
  const called = new Set([...kit.slice(kit.indexOf('export const OP')).matchAll(/^\s+(\w+): '\w+',?$/gm)].map((m) => m[1]))
  assert.deepEqual([...called].sort(), ['addAnnotation', 'addNotesFile', 'define', 'getReaderSettings', 'listAnnotations', 'putReaderSettings', 'removeAnnotation', 'saveNotesFile', 'updateAnnotation'])
  for (const id of called) {
    assert.ok(documented.has(id), `${id} is documented`)
    assert.equal(documented.get(id).op['x-witty-auth'], 'user', `${id} is called by the view as the person`)
  }
  for (const id of ['readerInfo', 'readerPage', 'readerChapter', 'readerSearch']) assert.equal(documented.get(id).op['x-witty-auth'], 'host', id)
  assert.equal(documented.get('readerInfo').path, '/reader/{item}/info')
  assert.equal(documented.get('readerPage').path, '/reader/{item}/pages/{n}')
  assert.equal(documented.get('readerChapter').path, '/reader/{item}/chapter')
  assert.equal(documented.get('readerSearch').path, '/reader/{item}/search')
  const params = (id) => (documented.get(id).op.parameters ?? []).map((p) => p.name)
  assert.deepEqual(params('readerChapter'), ['item', 'path'])
  assert.deepEqual(params('readerSearch'), ['item', 'q'])
  assert.deepEqual(params('define'), ['word'])
})

test('witty.json names every format and ending, the scan, the dictionary host and the person\'s settings', () => {
  const formats = ['epub', 'mobi', 'azw', 'azw3', 'pdb', 'fb2', 'docx', 'odt', 'doc', 'rtf', 'md', 'html', 'txt']
  assert.deepEqual(manifest.extends.readers, [{ formats, view: 'read', book: true }])
  assert.deepEqual(manifest.extends.scan.libraryKinds, ['books'])
  assert.equal(manifest.extends.scan.extensions.length, 21)
  for (const e of manifest.extends.scan.extensions) assert.match(e, /^\.[a-z0-9]+$/)
  assert.deepEqual(manifest.events.subscribe.map((e) => e.type ?? e), ['user.deleted', 'library.item.added', 'library.item.changed', 'library.item.removed', 'library.scan.finished'])
  assert.equal(manifest.processes.main.run, 'on-demand')
  assert.equal(manifest.processes.main.idleStop, '2m')
  const net = manifest.permissions.find((p) => p.capability === 'network')
  assert.deepEqual([net.hosts, net.optional], [['api.dictionaryapi.dev'], true])
  assert.deepEqual([manifest.data.backup, manifest.data.personal], ['saves', true])
  assert.ok(manifest.permissions.some((p) => p.capability === 'features.use' && p.features.includes('reader.ink')), 'WittyInk\'s study-tool choices')
  assert.deepEqual(manifest.uses, [{ name: 'reader.ink', range: '>=1.0.0 <2.0.0', optional: true }], 'and the reader works without it')
  const rows = Object.entries(settings.properties).filter(([, v]) => v['x-witty-scope'] === 'person').map(([k]) => k).sort()
  assert.deepEqual(rows, ['brightness', 'font', 'justify', 'layout', 'lineSpacing', 'margins', 'pageColour', 'readAloudSpeed', 'textSize', 'warmth'])
  // The reader reads the same rows from EpubReader.tsx's fromSettings.
  const reader = readFileSync(join(root, 'web/read/EpubReader.tsx'), 'utf8')
  for (const k of rows) assert.ok(reader.includes(k), `${k} is read by the reader`)
  assert.deepEqual(settings.properties.textSize, { ...settings.properties.textSize, type: 'integer', minimum: 60, maximum: 250, default: 100 })
  assert.deepEqual(settings.properties.readAloudSpeed.oneOf.map((c) => c.const), ['0.75', '1', '1.25', '1.5', '2'])
  assert.equal(settings.properties.dictionary['x-witty-scope'], undefined, 'the dictionary is the administrator\'s')
  for (const v of Object.values(settings.properties)) assert.equal(v['x-witty-page'], 'books')
})

test('screens.json has the bookshelf, the administrator\'s page, something for everyone, and only icons of the catalogue', () => {
  assert.equal(screens.module, manifest.id)
  assert.equal(screens.views, undefined)
  assert.deepEqual(screens.pages.map((p) => p.id), ['wittyebook', 'wittyebook-book', 'wittyebook-series', 'wittyebook-author', 'wittyebook-format', 'wittyebook-genre', 'wittyebook-admin'])
  assert.deepEqual(manifest.ui.documents, ['screens.json'])
  const admin = screens.pages.find((p) => p.id === 'wittyebook-admin')
  assert.equal(admin.kind, 'custom')
  assert.ok(admin.sections.some((x) => x.component === 'Text' && !x.when), 'text for everyone, with no library and for non-administrators')
  const scan = admin.sections.find((x) => x.id === 'scan')
  assert.deepEqual([scan.source, scan.repeat], [{ item: '$each', type: 'libraryScan' }, { over: 'libraries', kinds: ['books'] }])
  assert.ok(scan.props.empty === 'message' && /administrators/.test(scan.props.emptyText), 'non-administrators are told, not shown nothing')
  assert.ok(admin.sections.some((x) => x.component === 'Button' && !x.when), 'a button a remote can stop on, always there')
  assert.deepEqual(screens.navigation.map((n) => [n.page, n.when, n.placement]), [['wittyebook', { hasLibrary: 'books' }, { phone: 'more' }]])
  // What sets the reader up is in Settings, for administrators.
  assert.deepEqual(manifest.extends.menus.map((e) => [e.menu, e.admin, e.run.page]), [['admin', true, 'wittyebook-admin']])
  // The names in the SDK's schemas/sdui/9/catalogue/icons.json (at the pinned revision).
  const icons = ['album', 'artist', 'audiobook', 'book', 'calendar', 'chart', 'check', 'clock', 'close', 'collection', 'comic', 'devices', 'disc', 'download', 'expand', 'filter', 'fire', 'folder', 'game', 'globe', 'grid', 'guide', 'heart', 'history', 'home', 'info', 'kids', 'library', 'list', 'live', 'mic', 'more', 'movie', 'music', 'photo', 'play', 'plug', 'plus', 'podcast', 'radio', 'record', 'search', 'settings', 'share', 'show', 'shuffle', 'sort', 'sparkles', 'star', 'tv', 'user', 'users', 'video', 'warning']
  const named = new Set()
  const walk = (list) => { for (const x of list ?? []) { if (x.props?.icon) named.add(x.props.icon); walk(x.children) } }
  for (const p of screens.pages) { if (p.icon) named.add(p.icon); walk(p.sections) }
  for (const n of screens.navigation) named.add(n.icon)
  for (const n of named) assert.ok(icons.includes(n), `${n} is an icon of the catalogue`)
  assert.equal(screens.settings, undefined, 'settings come from settings.json')
})

test('the 0.9 files are gone', () => {
  for (const f of ['module.json', 'integration.json', 'sdui.json', 'sdui', 'register.ts', 'index.ts', 'EpubReader.tsx', 'ebook.css', 'turnKeys.ts']) assert.ok(!existsSync(join(root, f)), `${f} is still here`)
})

test('screens.json passes `witty screens check --strict`', { skip: !process.env.WITTY_SCREENS && 'set WITTY_SCREENS to a witty program that has `screens`' }, () => {
  const out = execFileSync(process.env.WITTY_SCREENS, ['screens', 'check', '--strict', '-C', root, 'screens.json'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] })
  assert.ok(out.length >= 0)
})

test('every setting reads as plain words and every choice has a name', () => {
  for (const [key, p] of Object.entries(json('settings.json').properties)) {
    assert.equal(p.enum, undefined, `${key}: choices are oneOf, each with a title`)
    for (const c of p.oneOf ?? []) assert.ok(c.title?.trim(), `${key}: ${c.const} has a title`)
    assert.doesNotMatch(p.description ?? '', /choices:|\(Group|Key[A-Z]/, key)
  }
})
