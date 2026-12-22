// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a note (a bookmark, a highlight or handwriting) may say. A highlight is found again by the text it quotes,
//! with a little before and after, whatever the font or screen. Ink keeps its points in `data`, relative to the word it was
//! drawn by. [`crate::store`] keeps them.

use crate::store::Note;
use serde_json::Value;

/// The most notes a person may have in one book.
pub const MOST_NOTES: usize = 20_000;

/// The most one stroke's JSON may be, in bytes: a long, dense pen stroke is about 20 KB.
pub const MOST_INK: usize = 256 << 10;

/// The most a request to add a note may be: a stroke and the words around it.
pub const MOST_BODY: usize = MOST_INK + 32 * 1024;

const COLOURS: [&str; 5] = ["yellow", "green", "blue", "pink", ""];

/// Why a note isn't taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// It isn't a note: what is wrong.
    Bad(&'static str),
    /// It is larger than a note may be.
    TooLarge(&'static str),
}

/// A named colour, `#rrggbb`, or none.
pub fn colour_ok(c: &str) -> bool {
    COLOURS.contains(&c) || (c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()))
}

/// At most `n` characters.
pub fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Checks a note and cuts its words to what is kept.
pub fn check(mut note: Note) -> Result<Note, Refused> {
    if !matches!(note.kind.as_str(), "bookmark" | "highlight" | "ink") {
        return Err(Refused::Bad("kind must be bookmark, highlight or ink"));
    }
    if !colour_ok(&note.color) {
        return Err(Refused::Bad("unknown colour"));
    }
    if note.kind == "bookmark" || (note.kind == "highlight" && note.data.is_empty()) {
        note.data.clear();
    } else if note.data.len() > MOST_INK {
        return Err(Refused::TooLarge("the stroke is too large"));
    } else if serde_json::from_str::<Value>(&note.data).is_err() {
        return Err(Refused::Bad("bad annotation data"));
    }
    if !note.pos.is_finite() {
        return Err(Refused::Bad("bad position"));
    }
    note.quote = clip(&note.quote, 4000);
    note.prefix = clip(&note.prefix, 200);
    note.suffix = clip(&note.suffix, 200);
    note.note = clip(&note.note, 10_000);
    Ok(note)
}
