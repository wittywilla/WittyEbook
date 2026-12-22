// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the server's scan asks of the module: which files are books it reads, what a book says about
//! itself (read from the start of the file, never the whole of it), and the cover a book carries,
//! which becomes the item's poster.

use crate::books::{Books, book_file};
use crate::formats::{BOOK_KIND, format_of, stem};
use crate::host::{FileId, HostSource, Hosting, Put};
use crate::model::Fail;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use witty::module::{Describe, Described, Identified, Identify};

/// The most a description is kept to, in characters.
const MOST_DESCRIPTION: usize = 2000;

/// Says whether a file is a book of the module's: every format it reads, by its ending.
pub fn identify(r: &Identify) -> Identified {
    if format_of(&r.path).is_none() {
        return Identified::default();
    }
    let (whole, name) = stem(&r.path);
    // Editions of one book in one folder, with the same name, are one item.
    Identified {
        claim: true,
        kind: Some(BOOK_KIND.into()),
        title: Some(name.to_owned()),
        group: Some(whole.to_owned()),
        ..Identified::default()
    }
}

/// What a book says about itself. A book that doesn't say, in what is read of it, is described by
/// nothing at all (the file name stays its title).
pub async fn describe<H: Hosting>(books: &Books, host: &H, r: &Describe) -> Result<Described, Fail> {
    let it = host.item(&r.item).await?;
    let Some((file, format)) = book_file(&it) else { return Ok(Described::default()) };
    let id = FileId { item: it.id.clone(), index: file.index, scan: Some((it.library.clone(), file.path.clone())) };
    let source = HostSource::new(host.clone(), id, file.size);
    let got = books.work(move || witty_ebook::details(&source, format)).await?;
    let Ok(d) = got else { return Ok(Described::default()) };
    let mut fields = BTreeMap::new();
    for (k, v) in [
        ("author", d.author.trim().to_owned()),
        ("language", d.language.trim().to_owned()),
        ("description", clip(plain(&d.description).trim())),
    ] {
        if !v.is_empty() {
            fields.insert(k.to_owned(), json!(v));
        }
    }
    let series = d.series.trim();
    if !series.is_empty() {
        fields.insert("series".to_owned(), json!(series));
        // The place in a series means nothing without one.
        if let Some(n) = place(&d.series_index) {
            fields.insert("number".to_owned(), json!(n));
        }
    }
    let genres = genres(&d.subjects);
    if !genres.is_empty() {
        fields.insert("genres".to_owned(), json!(genres));
    }
    if d.chapters > 0 {
        fields.insert("chapters".to_owned(), json!(d.chapters));
    }
    // Under the name comics use, so a server reads one field for both.
    if !d.direction.is_empty() {
        fields.insert("reading".to_owned(), json!(d.direction));
    }
    let title = Some(d.title.trim().to_owned()).filter(|t| !t.is_empty());
    Ok(Described { title, year: d.year(), fields })
}

/// A description's words without its markup: a book often writes it as HTML.
fn plain(s: &str) -> String {
    if !s.contains('<') {
        return s.to_owned();
    }
    let (mut out, mut rest) = (String::with_capacity(s.len()), s);
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        // A lone "<" is a word of the text.
        let Some(end) =
            rest[at..].find('>').filter(|_| rest[at + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!'))
        else {
            out.push('<');
            rest = &rest[at + 1..];
            continue;
        };
        out.push(' ');
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A book's place in its series as a number: `3.0` is 3, `3.5` is a story between two books.
fn place(s: &str) -> Option<String> {
    let n: f64 = s.trim().replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite() && (0.0..100_000.0).contains(n))?;
    Some(n.to_string())
}

/// The most genres a book is given.
const MOST_GENRES: usize = 10;

/// What a book says it is about, as genres: each once, whatever its case, and none that is a sentence.
fn genres(subjects: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for s in subjects.iter().flat_map(|s| s.split([',', ';'])) {
        let s = s.trim();
        if s.is_empty() || s.chars().count() > 60 || out.iter().any(|o| o.to_lowercase() == s.to_lowercase()) {
            continue;
        }
        out.push(s.to_owned());
        if out.len() == MOST_GENRES {
            break;
        }
    }
    out
}

fn clip(s: &str) -> String {
    s.chars().take(MOST_DESCRIPTION).collect()
}

/// What came of looking for a cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    /// The book's cover is the item's poster.
    Set,
    /// Not a book of the module's.
    NotMine,
    /// The item has a poster already.
    HasPoster,
    /// The book carries no cover, or none the server takes (over 2 MB, or not PNG, JPEG or WebP).
    None,
    /// An administrator chose the item's picture: left alone.
    Kept,
    /// The server doesn't let the module set this item's picture (yet).
    Refused,
}

/// Takes the cover of a book the module reads and makes it the item's poster.
pub async fn cover<H: Hosting>(books: &Books, host: &H, id: &str) -> Result<Cover, Fail> {
    let it = host.item(id).await?;
    if it.kind != BOOK_KIND || book_file(&it).is_none() {
        return Ok(Cover::NotMine);
    }
    if it.has_poster {
        return Ok(Cover::HasPoster);
    }
    let book = books.get(host, &it).await?;
    // Any size the book holds is read; one the server doesn't take as it is is drawn again to fit.
    let fitted = books.work(move || book.cover(witty_ebook::limits::MAX_RESOURCE).and_then(|c| crate::cover::fit(c.mime, c.data))).await?;
    let Some((mime, data)) = fitted else { return Ok(Cover::None) };
    Ok(match host.put_poster(id, mime, data).await? {
        Put::Done => Cover::Set,
        Put::Kept => Cover::Kept,
        Put::Refused => Cover::Refused,
    })
}

/// An item event: a book that was added or changed gets its cover.
pub async fn on_item<H: Hosting>(books: &Books, host: &H, data: &Value) -> Result<Cover, Fail> {
    let Some(id) = data.get("item").and_then(Value::as_str).filter(|i| !i.is_empty()) else { return Ok(Cover::NotMine) };
    if data.get("kind").and_then(Value::as_str).is_some_and(|k| k != BOOK_KIND) {
        return Ok(Cover::NotMine);
    }
    cover(books, host, id).await
}
