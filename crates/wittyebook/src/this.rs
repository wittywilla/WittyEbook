// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the bookshelf ([`crate::shelf`], [`crate::sources`]) needs to know of this module: its name,
//! the formats it reads, and the words for its books. The rest of the shelf is the same in every
//! reader module.

use crate::formats;
use crate::model::Fail;
use crate::state::State;
use crate::store::Db;

/// The module's id: its fields, sources, commands and pages begin with it.
pub const MODULE: &str = "wittyebook";
/// The module's name.
pub const NAME: &str = "WittyEbook";
/// The kinds of item its books are.
pub const KINDS: &[&str] = &[formats::BOOK_KIND];
/// One of its books, and more of them.
pub const NOUN: (&str, &str) = ("book", "books");
/// The field with who wrote it.
#[cfg(test)]
pub const AUTHOR_FIELD: &str = "author";
/// What the person who wrote it is called.
pub const AUTHOR: &str = "Author";
/// The field with how long it is, and one of those and more.
pub const LENGTH: (&str, &str, &str) = ("chapters", "chapter", "chapters");
/// The picture that stands for one with no cover.
pub const ICON: &str = "book";

pub use witty_ebook::export::Mark;
pub use witty_ebook::formats::{format_name, id_of as format_id};

/// Where a book is in its series, in words.
pub fn place_words(number: &str, _volume: &str) -> String {
    if number.is_empty() { String::new() } else { format!("Book {number}") }
}

/// The person's notes in a book, in reading order.
pub fn marks(state: &State, user: &str, item: &str) -> Result<Vec<Mark>, Fail> {
    let notes = state.db()?.notes(user, item)?;
    Ok(notes
        .into_iter()
        .map(|n| Mark { id: n.id, kind: n.kind, chapter: n.chapter, quote: n.quote, note: n.note, color: n.color })
        .collect())
}

/// Removes one of the person's notes.
pub fn remove_mark(state: &State, user: &str, item: &str, id: i64) -> Result<(), Fail> {
    Ok(state.db()?.delete(user, item, id)?)
}

/// What a chapter or page is called when it has no name.
pub fn chapter_words(chapter: i64) -> String {
    format!("Chapter {}", chapter + 1)
}

/// Removes one of the person's notes, given the database.
pub fn remove_note(db: &Db, user: &str, item: &str, id: i64) -> Result<(), Fail> {
    Ok(db.delete(user, item, id)?)
}
