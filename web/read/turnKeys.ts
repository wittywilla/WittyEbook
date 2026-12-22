// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The keys that turn a page: a keyboard's arrows, space and page keys, and a TV remote's
// Channel buttons. With a panel or pop-up open (contents, search, a definition, a footnote, a
// selection's menu) they belong to it, so a remote can move through it without turning pages
// behind it.

export function turnFor(key: string, overlay: boolean): -1 | 0 | 1 {
  if (overlay) return 0
  switch (key) {
    case 'ArrowRight': case ' ': case 'PageDown': case 'ChannelDown': return 1
    case 'ArrowLeft': case 'PageUp': case 'ChannelUp': return -1
    default: return 0
  }
}
