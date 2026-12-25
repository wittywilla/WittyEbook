// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Where a chapter is shown. 0.9 put it in a frame and reached into the frame's document. A view can't
// (see docs/VIEWS.md, "Loading a chapter"), so the chapter's HTML, which the host made safe, is put in
// a shadow root of the view's own document, and the reader selects in it, marks it up, measures it and
// follows its links from there. The element that has the shadow root is the page: it scrolls and, laid
// out in columns, it pages. Inside are the chapter's styles (the module turned `html` and `body` in
// them into `:host`) and one element, `.wk-body`, with its content.

/** A chapter's place in the page. */
export type Box = {
  /** The element the page is laid out and scrolled in; the shadow root's host. */
  el: HTMLElement
  /** Its shadow root. */
  root: ShadowRoot
  /** The chapter's content, where `body` was. */
  body: HTMLElement
  /** The reader's own rules, over the chapter's. */
  style: HTMLStyleElement
  /** Holds the chapter's `<style>` elements, which stay out of its text. */
  sheet: HTMLElement
}

/** Elements that are never kept, whatever the host sent. */
const NEVER = 'script, iframe, frame, frameset, object, embed, applet, base, meta, link, form, template, noscript'

/** Makes the shadow root of an element, once. */
export function mountBox(el: HTMLElement): Box {
  const root = el.shadowRoot ?? el.attachShadow({ mode: 'open' })
  root.replaceChildren()
  const style = document.createElement('style')
  style.id = 'wms-style'
  const sheet = document.createElement('div')
  sheet.hidden = true
  sheet.className = 'wk-sheet'
  const body = document.createElement('div')
  body.className = 'wk-body'
  root.append(style, sheet, body)
  return { el, root, body, style, sheet }
}

/**
 * Removes what must not be in a chapter: the host took it out, and this makes sure again with what
 * is about to be shown (script and frames, event handlers, `javascript:` addresses, and addresses of
 * anywhere but the chapter's own pictures).
 */
export function scrub(tree: ParentNode, trusted: ReadonlySet<string> = new Set()) {
  tree.querySelectorAll(NEVER).forEach((n) => n.remove())
  for (const el of Array.from(tree.querySelectorAll('*'))) {
    for (const a of Array.from(el.attributes)) {
      const name = a.name.toLowerCase()
      const value = a.value.trim().toLowerCase()
      if (name.startsWith('on')) el.removeAttribute(a.name)
      else if ((name === 'href' || name === 'src' || name === 'xlink:href' || name === 'action' || name === 'formaction') && /^(javascript|vbscript):/.test(value.replace(/[\u0000- ]/g, ''))) el.removeAttribute(a.name)
      else if (name === 'src' && /^(https?:)?\/\//.test(value) && !trusted.has(a.value.trim())) el.removeAttribute(a.name)
    }
  }
}

/** A picture that can't be shown gives way to its words, quietly, where the browser would draw a broken box. */
function words(img: Element) {
  const said = img.getAttribute('alt')?.trim()
  if (!said) return img.remove()
  const span = document.createElement('span')
  span.className = 'wk-nopic'
  span.textContent = said
  img.replaceWith(span)
}

/**
 * A book's own `prefers-color-scheme` rules follow the colour of the page, not the look of the app: a chapter is in
 * the view's document, so the browser would answer them with the app's.
 */
export function schemeCss(css: string, dark: boolean): string {
  return css.replace(/\(\s*prefers-color-scheme\s*:\s*(dark|light)\s*\)/gi, (_, k: string) => ((k.toLowerCase() === 'dark') === dark ? '(min-width:0px)' : '(max-width:0px)'))
}

const written = new WeakMap<Element, string>()

/** Makes the chapter's own style sheets follow a dark or a light page. */
export function followScheme(box: Pick<Box, 'sheet'>, dark: boolean) {
  for (const style of Array.from(box.sheet.querySelectorAll('style'))) {
    const own = written.get(style) ?? style.textContent ?? ''
    written.set(style, own)
    const now = schemeCss(own, dark)
    if (now !== style.textContent) style.textContent = now
  }
}

/** Puts a chapter in the box: its styles aside, the rest as the content. */
export function loadChapter(box: Box, html: string, trusted: ReadonlySet<string> = new Set()) {
  const t = document.createElement('template')
  t.innerHTML = html
  scrub(t.content, trusted)
  const styles = Array.from(t.content.querySelectorAll('style'))
  box.sheet.replaceChildren(...styles)
  for (const img of Array.from(t.content.querySelectorAll('img'))) {
    if (!img.getAttribute('src')) words(img)
    else img.addEventListener('error', () => words(img), { once: true })
  }
  box.body.replaceChildren(t.content)
}

/** The text of a chapter as one string, with the text node behind each part. */
export type TextIdx = { text: string; nodes: { node: Text; start: number }[] }

export function textIndex(box: Pick<Box, 'body'>): TextIdx {
  const nodes: TextIdx['nodes'] = []
  let text = ''
  const walker = document.createTreeWalker(box.body, NodeFilter.SHOW_TEXT)
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    nodes.push({ node: n as Text, start: text.length })
    text += n.nodeValue || ''
  }
  return { text, nodes }
}

/** The part of the viewport the page is in: what its coordinates are measured from. */
export const origin = (box: Pick<Box, 'el'>) => box.el.getBoundingClientRect()

/** What a selection in a shadow root is: a range, or none. */
export function selectedRange(box: Pick<Box, 'root'>, doc: Document = document): Range | null {
  const root = box.root as ShadowRoot & { getSelection?: () => Selection | null }
  // Chrome gives a shadow root its own getSelection.
  const own = typeof root.getSelection === 'function' ? root.getSelection() : null
  if (own && own.rangeCount && !own.isCollapsed) return own.getRangeAt(0)
  const s = doc.getSelection() as (Selection & { getComposedRanges?: (o: { shadowRoots: ShadowRoot[] } | ShadowRoot[]) => StaticRange[] }) | null
  if (!s || !s.rangeCount) return null
  // The standard way (Safari, and others as they come): composed ranges that see into the shadow root.
  if (typeof s.getComposedRanges === 'function') {
    let found: StaticRange[] = []
    try { found = s.getComposedRanges({ shadowRoots: [box.root] }) } catch { found = s.getComposedRanges([box.root]) }
    const r = found[0]
    if (r && !r.collapsed && box.root.contains(r.startContainer)) {
      const out = doc.createRange()
      out.setStart(r.startContainer, r.startOffset)
      out.setEnd(r.endContainer, r.endOffset)
      return out
    }
    return null
  }
  // Elsewhere (Firefox) a selection in a shadow root is kept as it is.
  const r = s.getRangeAt(0)
  return !r.collapsed && box.root.contains(r.startContainer) ? r : null
}

/** Clears the selection made in the box. */
export function clearSelection(box: Pick<Box, 'root'>, doc: Document = document) {
  const root = box.root as ShadowRoot & { getSelection?: () => Selection | null }
  ;(typeof root.getSelection === 'function' ? root.getSelection() : null)?.removeAllRanges()
  doc.getSelection()?.removeAllRanges()
}

/** The text offset under a point of the viewport, or -1. */
export function offsetAtPoint(box: Pick<Box, 'root' | 'body'>, idx: TextIdx, x: number, y: number, doc: Document = document): number {
  const d = doc as Omit<Document, 'caretPositionFromPoint' | 'caretRangeFromPoint'> & { caretPositionFromPoint?: (x: number, y: number, o?: { shadowRoots: ShadowRoot[] }) => { offsetNode: Node; offset: number } | null; caretRangeFromPoint?: (x: number, y: number) => Range | null }
  let node: Node | null = null
  let off = 0
  if (d.caretPositionFromPoint) {
    let c: { offsetNode: Node; offset: number } | null = null
    try { c = d.caretPositionFromPoint(x, y, { shadowRoots: [box.root] }) } catch { c = d.caretPositionFromPoint(x, y) }
    if (c) { node = c.offsetNode; off = c.offset }
  }
  let hit = idx.nodes.find((n) => n.node === node)
  if (hit) return hit.start + off
  // The browser can't see into the shadow root from the document: look at the characters under the point.
  const el = box.root.elementFromPoint(x, y)
  for (const n of idx.nodes) {
    if (el && el !== box.body && !el.contains(n.node)) continue
    const len = (n.node.nodeValue || '').length
    const r = doc.createRange()
    for (let i = 0; i < len; i++) {
      r.setStart(n.node, i)
      r.setEnd(n.node, i + 1)
      for (const q of Array.from(r.getClientRects())) {
        if (x >= q.left && x < q.right && y >= q.top && y < q.bottom) { hit = n; return n.start + (x - q.left > q.width / 2 ? i + 1 : i) }
      }
    }
  }
  return -1
}

/**
 * The chapter's HTML with every `wkres:<path>` (how the module names a picture or font of the book, in markup and in
 * styles) made the address the host gives for that path: `urlOf` is `witty.reader.chapter(path)`'s, kept by the kit. A
 * resource that has no address is left empty, so the browser skips it and the text is still there.
 */
export async function resolveResources(html: string, urlOf: (path: string) => string | Promise<string>, given?: Set<string>): Promise<string> {
  const re = /wkres:([A-Za-z0-9._~/%-]+)/g
  const found = new Set<string>()
  for (const m of html.matchAll(re)) found.add(m[1])
  if (!found.size) return html
  const urls = new Map<string, string>()
  await Promise.all(
    [...found].map(async (f) => {
      let path = f
      try { path = decodeURIComponent(f) } catch { /* as it is */ }
      const url = await Promise.resolve(urlOf(path)).catch(() => '')
      // Each address the host gave is one of the book's own: the only outside `src` a chapter keeps.
      if (url) given?.add(url)
      urls.set(f, url)
    }),
  )
  return html.replace(re, (_, f: string) => urls.get(f) ?? '')
}
