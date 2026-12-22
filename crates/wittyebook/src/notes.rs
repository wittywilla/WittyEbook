// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's notes in a book: bookmarks, highlights and handwriting (`GET`, `POST`, `PUT` and `DELETE /reader/{item}/annotations`).
//! A highlight is found again by the text it quotes, with a little before and after, whatever the
//! font or screen. Ink keeps its points in `data`, relative to the word it was drawn by.

use crate::host::Hosting;
use crate::model::{Fail, Who};
use crate::store::{Db, Note};
use serde::Deserialize;
use serde_json::{Value, json};

/// The most notes a person may have in one book.
pub const MOST_NOTES: usize = 20_000;

/// The most one stroke's JSON may be, in bytes: a long, dense pen stroke is about 20 KB.
pub const MOST_INK: usize = 256 << 10;

/// The most a request to add a note may be: a stroke and the words around it.
pub const MOST_BODY: usize = MOST_INK + 32 * 1024;

const COLOURS: [&str; 5] = ["yellow", "green", "blue", "pink", ""];

/// An item's id, as a host writes one: letters, digits, "-" and "_".
pub fn item_id(id: &str) -> Result<&str, Fail> {
    let fits = !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if fits { Ok(id) } else { Err(Fail::not_found()) }
}

/// A note's number.
fn note_id(id: &str) -> Result<i64, Fail> {
    id.parse::<i64>().ok().filter(|&n| n > 0).ok_or_else(Fail::not_found)
}

/// A named colour, `#rrggbb`, or none.
fn colour_ok(c: &str) -> bool {
    COLOURS.contains(&c) || (c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()))
}

/// At most `n` characters.
fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// What a request to change a note says.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Patch {
    color: String,
    note: String,
}

/// GET: the person's notes in the book, in reading order.
pub async fn list<H: Hosting>(host: &H, db: &Db, who: &Who, item: &str) -> Result<Value, Fail> {
    let item = item_id(item)?;
    host.visible(item).await?;
    Ok(json!({"annotations": db.notes(&who.id, item)?}))
}

/// POST: adds a note. What a note may say is checked here; the host has already said the person may
/// open the book.
pub async fn add<H: Hosting>(host: &H, db: &Db, who: &Who, item: &str, body: &[u8]) -> Result<Value, Fail> {
    let item = item_id(item)?;
    if body.len() > MOST_BODY {
        return Err(Fail::limit("the note is too large"));
    }
    let mut note: Note = serde_json::from_slice(body).map_err(|_| Fail::bad("that isn't a note"))?;
    if !matches!(note.kind.as_str(), "bookmark" | "highlight" | "ink") {
        return Err(Fail::bad("kind must be bookmark, highlight or ink"));
    }
    if !colour_ok(&note.color) {
        return Err(Fail::bad("unknown colour"));
    }
    if note.kind == "bookmark" || (note.kind == "highlight" && note.data.is_empty()) {
        note.data.clear();
    } else if note.data.len() > MOST_INK {
        return Err(Fail::limit("the stroke is too large"));
    } else if serde_json::from_str::<Value>(&note.data).is_err() {
        return Err(Fail::bad("bad annotation data"));
    }
    if !note.pos.is_finite() {
        return Err(Fail::bad("bad position"));
    }
    note.quote = clip(&note.quote, 4000);
    note.prefix = clip(&note.prefix, 200);
    note.suffix = clip(&note.suffix, 200);
    note.note = clip(&note.note, 10_000);
    host.visible(item).await?;
    if db.count(&who.id, item)? >= MOST_NOTES {
        return Err(Fail::limit("this book has as many notes as it can hold"));
    }
    note.item_id = item.to_owned();
    Ok(json!({"annotation": db.add(&who.id, &note)?}))
}

/// PUT: changes a note's colour and words, and nothing else of it.
pub async fn update<H: Hosting>(host: &H, db: &Db, who: &Who, item: &str, id: &str, body: &[u8]) -> Result<Value, Fail> {
    let item = item_id(item)?;
    let id = note_id(id)?;
    let patch: Patch = serde_json::from_slice(body).map_err(|_| Fail::bad("that isn't a note"))?;
    if !colour_ok(&patch.color) {
        return Err(Fail::bad("unknown colour"));
    }
    host.visible(item).await?;
    db.update(&who.id, item, id, &patch.color, &clip(&patch.note, 10_000))?;
    Ok(json!({}))
}

/// DELETE: removes one of the person's notes.
pub async fn remove<H: Hosting>(host: &H, db: &Db, who: &Who, item: &str, id: &str) -> Result<Value, Fail> {
    let item = item_id(item)?;
    let id = note_id(id)?;
    host.visible(item).await?;
    db.delete(&who.id, item, id)?;
    Ok(json!({}))
}
