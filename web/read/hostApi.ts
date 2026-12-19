// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the reader asks of the app besides the book: to put text on the clipboard and to open a web
// address. The SDK revision that is coming gives the bridge `witty.copy` and `witty.open`; until it
// lands the reader uses them when they are there and does what a page can without them.
// TODO(sdk): drop the fallbacks when the bridge has both (see docs/RUST-PORT.md).

type Bridge = { copy?: (o: { text: string }) => Promise<unknown>; open?: (o: { url: string }) => Promise<unknown> }

let bridge: Bridge = {}

/** Gives the reader the bridge it was connected with. */
export const useBridge = (b: unknown) => { bridge = (b ?? {}) as Bridge }

/** Puts text on the clipboard. Says whether it could. */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (typeof bridge.copy === 'function') { await bridge.copy({ text }); return true }
    // The view's `clipboard-write` feature lets the page do it itself.
    await navigator.clipboard.writeText(text)
    return true
  } catch { return false }
}

/** Opens a web address outside the book. Only http, https and mail addresses. */
export async function openOutside(url: string): Promise<void> {
  if (!/^(https?|mailto):/i.test(url)) return
  try {
    if (typeof bridge.open === 'function') { await bridge.open({ url }); return }
    window.open(url, '_blank', 'noopener,noreferrer')
  } catch { /* nothing opens: the address is left alone */ }
}
