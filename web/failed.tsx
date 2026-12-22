// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The screen for something that can't be opened: what happened, what to do about it, and buttons a
// keyboard or a remote can reach. It is drawn when there is no reader for the format, too.
import { useEffect, useRef } from 'react'
import './failed.css'

export type Words = { title: string; body: string }

const BACK = ['Escape', 'GoBack', 'BrowserBack', 'Back', 'XF86Back']

export function Failed({ title, body, retry, close }: Words & { retry?: () => void; close?: () => void }) {
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => { box.current?.querySelector('button')?.focus() }, [])
  useEffect(() => {
    if (!close) return
    const key = (e: KeyboardEvent) => { if (BACK.includes(e.key)) { e.preventDefault(); close() } }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [close])
  // The arrows of a remote move between the two buttons.
  const move = (e: React.KeyboardEvent) => {
    if (!['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) return
    const all = [...(box.current?.querySelectorAll('button') ?? [])]
    const to = all[all.indexOf(document.activeElement as HTMLButtonElement) + (e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : -1)]
    if (to) { e.preventDefault(); to.focus() }
  }
  return (
    <div className="wk-failed" role="alert" ref={box} onKeyDown={move}>
      <h1>{title}</h1>
      <p>{body}</p>
      <div>
        {retry && <button type="button" className="btn" onClick={retry}>Try again</button>}
        {close && <button type="button" className="btn ghost" onClick={close}>Close</button>}
      </div>
    </div>
  )
}
