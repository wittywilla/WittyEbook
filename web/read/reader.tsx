// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The reader view (views.read in witty.json): the host opens it for a book of any format the module
// reads, and the view talks to the host only through the view bridge (witty.js), built into the
// object WittyInk's readers were written against: readerHost (witty-reader.js) makes the book's part, and
// WittyInk's adaptHost the notes, settings, definitions, copy, open and save.
import { createRoot } from 'react-dom/client'
import { adaptHost, HostContext } from '@wittywilla/wittyink'
import '@wittywilla/wittyink/kit.css'
import { listen } from '../remote'
import { connect } from '../witty.js'
import { Failed, type Words } from '../failed'
import { keepPlace } from '../place'
import { readerHost } from './witty-reader.js'
import EpubReader from './EpubReader'

const root = createRoot(document.getElementById('root')!)

type Problem = { message?: string; code?: string; status?: number; fix?: string }

/** Why the book isn't open, in words: what happened, and what to do. */
function why(f: Problem, format: string): Words {
  if (f.code === 'WM4015' || f.code === 'WM4019') {
    return { title: 'No reader for this format', body: `WittyEbook has no reader for ${format ? `${format.toUpperCase()} files` : 'this kind of file'}. Another reader module may open it.` }
  }
  const more = [f.message, f.fix].filter(Boolean).map((s) => s!.trim().replace(/[^.!?]$/, '$&.')).join(' ')
  if (f.code === 'locked' || f.code === 'unreadable') return { title: 'This book can\'t be opened', body: more ? more[0].toUpperCase() + more.slice(1) : 'The file may be damaged.' }
  if (f.status === 404) return { title: 'This book isn\'t here', body: 'It was moved or removed, or you may not open it.' }
  return { title: 'This book can\'t be opened right now', body: more || 'Something went wrong. Try again in a moment.' }
}

let witty: Awaited<ReturnType<typeof connect>> | undefined

/** Opens the book, or says why it can't be and lets the person try again. */
async function open() {
  let format = ''
  try {
    if (!witty) {
      witty = await connect()
      listen(witty as never)
      document.documentElement.dataset.mode = witty.hello.theme?.mode ?? 'dark'
      document.documentElement.classList.toggle('tv-mode', witty.hello.device === 'tv')
      witty.on('theme.changed', (t: { mode?: string }) => { if (t?.mode) document.documentElement.dataset.mode = t.mode })
    }
    format = String(witty.params?.format ?? '')
    const { call } = witty
    const base = await keepPlace((op, args) => call(op, args), String(witty.params?.item ?? ''), await readerHost(witty))
    const host = await adaptHost(witty as never, base as never)
    if (host.failure) throw Object.assign(new Error(host.failure.message), { problem: host.failure })
    if (!host.epub?.info.spine.length) throw Object.assign(new Error('It has no chapters to read.'), { problem: { code: 'unreadable', message: 'It has no chapters to read.' } })
    document.title = host.book.title
    root.render(<HostContext.Provider value={host}><EpubReader /></HostContext.Provider>)
  } catch (e) {
    const problem = (e as { problem?: Problem }).problem ?? { message: (e as Error)?.message }
    const w = witty
    // A format without a reader stays without one: there is nothing to try again.
    const never = problem.code === 'WM4015' || problem.code === 'WM4019'
    root.render(<Failed {...why(problem, format)} retry={never ? undefined : () => { root.render(<div className="spinner" role="status" aria-label="Opening the book" />); void open() }} close={w && (() => void w.close())} />)
  }
}
void open()
