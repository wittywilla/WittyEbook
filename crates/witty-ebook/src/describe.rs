// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a book says about itself, made into what a library keeps of it: the title, the year and the fields
//! (author, language, description, series, number, genres, chapters, reading direction).

use crate::{Details, Format, Result};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// The most a description is kept to, in characters.
const MOST_DESCRIPTION: usize = 2000;

/// What a library keeps of a book.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Described {
    /// The title, when the book says one.
    pub title: Option<String>,
    /// The year, when it says one.
    pub year: Option<i64>,
    /// The other fields; what the book doesn't say is left out.
    pub fields: BTreeMap<String, Value>,
}

/// The fields of what a book says.
pub fn describe(d: &Details) -> Described {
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
    // Under the name comics use, so a library reads one field for both.
    if !d.direction.is_empty() {
        fields.insert("reading".to_owned(), json!(d.direction));
    }
    let title = Some(d.title.trim().to_owned()).filter(|t| !t.is_empty());
    Described { title, year: d.year(), fields }
}

/// [`describe`] for a book on disk, read from its start: no scan of a library is needed.
pub fn describe_path(path: &Path) -> Result<Described> {
    let format = Format::of_path(path)?;
    Ok(describe(&crate::details(&crate::FileSource::open(path)?, format)?))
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
