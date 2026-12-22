// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// A remote, the lock screen or a headset while the reader is the active player: next and previous turn the page,
// stop closes the book (which keeps the place). The host does it itself when the reader says it didn't.

export type Turn = 'next' | 'previous' | 'stop'
/** Whether the reader did it. */
type Reader = (turn: Turn) => boolean

let reader: Reader | undefined

/** The reader on show takes the remote's turns until the returned function is called. */
export function onRemote(r: Reader): () => void {
  reader = r
  return () => { if (reader === r) reader = undefined }
}

/** Passes the host's `control` requests to the reader on show. Called once, on connecting. */
export function listen(host: { on(name: 'control', f: (c: { action?: string }) => boolean): unknown }) {
  host.on('control', (c) => (c?.action === 'next' || c?.action === 'previous' || c?.action === 'stop') && (reader?.(c.action) ?? false))
}
