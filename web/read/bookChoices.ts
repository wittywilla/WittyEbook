// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Display choices for one book are kept with the person's settings under `books`, by the book's key: only the latest
// few books, so the settings stay small (16 KB at most).

export const MOST_BOOKS = 40
export type BookChoices = Record<string, Record<string, unknown>>

/** The books' choices in the person's settings. */
export const booksOf = (v: Record<string, unknown> | undefined): BookChoices =>
  v?.books && typeof v.books === 'object' && !Array.isArray(v.books) ? (v.books as BookChoices) : {}

/** The books' choices with this book's set (or, with none, left out), the oldest dropped past `MOST_BOOKS`. */
export function withBook(books: BookChoices, key: string, choices: Record<string, unknown> | null): BookChoices {
  const { [key]: _gone, ...rest } = books
  const next = choices ? { ...rest, [key]: choices } : rest
  const keys = Object.keys(next)
  return Object.fromEntries(keys.slice(Math.max(0, keys.length - MOST_BOOKS)).map((k) => [k, next[k]]))
}
