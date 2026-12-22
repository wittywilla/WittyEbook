// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Where the person is in the book, kept by the module too (PUT /reader/{item}/place): the shelf's pages
// show it, on any host. The host's own place, which the reader kit saves, opens the book.

type Call = (operation: string, args?: { path?: Record<string, string | number>; body?: unknown }) => Promise<any>
type Base = { start: number; saveProgress(position: number, total: number): void; flushProgress?(): void; close(): void }

/** What the reader says when the last page is on show, or isn't any more. */
export type Finishing = { finished?(done: boolean): void }

/** How long after the last turn the place is kept. */
const AFTER = 1500

/**
 * Makes `base` keep each place with the module as well, and open at the module's own place when the host has none.
 * Nothing here can stop a book from opening: a place that can't be kept is only not kept.
 */
export async function keepPlace<T extends Base>(call: Call, item: string, base: T): Promise<T & Finishing> {
  const path = { item }
  const before = await call('getPlace', { path }).then((a) => a?.place ?? null, () => null) as { position: number; done: boolean } | null
  if (!(base.start > 0) && before && !before.done && before.position > 0) base.start = before.position
  // Opening a finished book to look at it leaves it finished: it is begun again with the first turn.
  let still = before?.done === true
  let at: [number, number] | null = null
  let done = false
  let sent = ''
  let timer: ReturnType<typeof setTimeout> | undefined
  const flush = () => {
    clearTimeout(timer)
    if (!at || still) return
    const [position, total] = at
    const place = { position: Math.max(0, Math.min(position, total)), total, done }
    const now = JSON.stringify(place)
    if (now === sent) return
    sent = now
    call('putPlace', { path, body: place }).catch(() => { if (sent === now) sent = '' })
  }
  const later = () => { clearTimeout(timer); timer = setTimeout(flush, AFTER) }
  document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'hidden') flush() })
  const { saveProgress, flushProgress, close } = base
  return Object.assign(base, {
    saveProgress(position: number, total: number) {
      if (still && at && Math.abs(position - at[0]) > 0.002) still = false
      at = [position, total]
      later()
      saveProgress.call(base, position, total)
    },
    flushProgress() { flush(); flushProgress?.call(base) },
    close() { flush(); close.call(base) },
    finished(now: boolean) { if (now !== done) { done = now; if (at) later() } },
  })
}
