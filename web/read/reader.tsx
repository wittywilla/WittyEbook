// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The reader view (views.read in witty.json): the host opens it for a book of any format the module
// reads, and the view talks to the host only through the view bridge (witty.js), built into the
// object WittyInk's readers were written against: readerHost (witty-reader.js) makes the book's part, and
// WittyInk's adaptHost the notes, settings, definitions, copy, open and save.
import { createRoot } from 'react-dom/client'
import { adaptHost, HostContext } from '@wittywilla/wittyink'
import '@wittywilla/wittyink/kit.css'
import { connect } from '../witty.js'
import { readerHost } from './witty-reader.js'
import EpubReader from './EpubReader'

const root = createRoot(document.getElementById('root')!)

/** What the person sees when there is no book to read. */
const say = (text: string) => root.render(<div className="wk-fail" role="alert">{text}</div>)

try {
  const witty = await connect()
  document.documentElement.dataset.mode = witty.hello.theme?.mode ?? 'dark'
  witty.on('theme.changed', (t: { mode?: string }) => { if (t?.mode) document.documentElement.dataset.mode = t.mode })
  const host = await adaptHost(witty, await readerHost(witty))
  if (host.failure) throw new Error([host.failure.message, host.failure.fix].filter(Boolean).join(' '))
  if (!host.epub) throw new Error('This book has no chapters to read.')
  root.render(<HostContext.Provider value={host}><EpubReader /></HostContext.Provider>)
} catch (e) {
  say((e as Error)?.message || 'This book could not be opened.')
}
