// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Where the person is in a book: the chapter and how far into its text, as one number,
// "<chapter>.<fraction>" (chapter 3 a quarter in is 3.25). The host keeps it with the book's progress
// and gives it back as `start` the next time.

/** The most a fraction may be: a place is never the start of the next chapter. */
export const MOST = 0.9999

/** The place at `fraction` of `chapter`'s text. */
export const locator = (chapter: number, fraction: number): number => {
  const f = Number.isFinite(fraction) ? Math.min(MOST, Math.max(0, fraction)) : 0
  return chapter + Math.round(f * 10000) / 10000
}

/** The chapter and fraction a saved place says, within a book of `chapters`. */
export const fromLocator = (start: number, chapters: number): { chapter: number; fraction: number } => {
  const s = Number.isFinite(start) && start > 0 ? start : 0
  const chapter = Math.min(Math.floor(s), Math.max(0, chapters - 1))
  return { chapter, fraction: s >= chapters ? 0 : s - Math.floor(s) }
}
