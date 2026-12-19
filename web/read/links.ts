// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What a link in a chapter goes to. The module has already turned a link to another document of the
// book into its path in the book (as `info().spine` has it, percent-encoded, with its `#` part), so
// nothing is worked out from where the chapter was.

export type Target =
  | { kind: 'outside'; url: string }
  | { kind: 'place'; chapter: number; anchor: string }
  | { kind: 'none' }

/** The part after `#`, as an element's id. */
const anchorOf = (s: string) => {
  try { return decodeURIComponent(s) } catch { return s }
}

/** Where a link goes: the web, a place in the book, or nowhere. `current` is the chapter it is in. */
export function resolveLink(spine: string[], current: number, href: string): Target {
  const h = href.trim()
  if (!h) return { kind: 'none' }
  if (/^[a-z][a-z0-9+.-]*:/i.test(h)) return /^(https?|mailto):/i.test(h) ? { kind: 'outside', url: h } : { kind: 'none' }
  const hash = h.indexOf('#')
  const file = hash < 0 ? h : h.slice(0, hash)
  const anchor = hash < 0 ? '' : anchorOf(h.slice(hash + 1))
  if (!file) return { kind: 'place', chapter: current, anchor }
  // As written (percent-encoded, like the spine), or decoded.
  let chapter = spine.indexOf(file)
  if (chapter < 0) {
    try { chapter = spine.indexOf(decodeURIComponent(file)) } catch { /* not encoded */ }
  }
  return chapter < 0 ? { kind: 'none' } : { kind: 'place', chapter, anchor }
}

/** Whether a link is a footnote's: its role says so, or its text is a number or a mark. */
export const isNoteLink = (epubType: string | null, role: string | null, text: string) =>
  /noteref/.test(epubType || role || '') || /^\[?[\divx*†‡§]{1,4}\]?$/i.test(text.trim())
