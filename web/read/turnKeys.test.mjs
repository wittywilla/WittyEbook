// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Which keys turn a page of a book, and when they're left to an open panel or pop-up.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { turnFor } from './turnKeys.ts'

test('right, space, Page Down and Channel down go on; left, Page Up and Channel up go back', () => {
  for (const k of ['ArrowRight', ' ', 'PageDown', 'ChannelDown']) assert.equal(turnFor(k, false), 1, k)
  for (const k of ['ArrowLeft', 'PageUp', 'ChannelUp']) assert.equal(turnFor(k, false), -1, k)
  for (const k of ['ArrowDown', 'Enter', 'a']) assert.equal(turnFor(k, false), 0, k)
})

test('with a panel or pop-up open, the keys are its own: no page turns behind it', () => {
  for (const k of ['ArrowRight', 'ArrowLeft', ' ', 'PageDown', 'PageUp', 'ChannelDown', 'ChannelUp']) assert.equal(turnFor(k, true), 0, k)
})
