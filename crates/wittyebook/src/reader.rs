// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the host asks of the module to open a book for a reader: what the book has, a chapter made
//! safe, and a search (`x-witty-auth: host` routes). The host has checked that the person may open
//! the item, and signs the addresses the reader's view fetches.

use crate::books::Books;
use crate::host::{Hosting, ItemInfo};
use crate::model::Fail;
use serde_json::{Value, json};
use witty_ebook::TocEntry;

/// The most hits a search gives.
pub const MOST_HITS: usize = 200;

/// The most a chapter may be, in bytes: what the host passes on.
pub const MOST_CHAPTER: usize = 8 << 20;

/// The longest question a search takes, in characters.
const MOST_QUESTION: usize = 200;

/// The item, when it is a book this module reads.
async fn book_item<H: Hosting>(host: &H, id: &str) -> Result<ItemInfo, Fail> {
    let it = host.item(id).await?;
    if it.kind != crate::formats::BOOK_KIND || crate::books::book_file(&it).is_none() {
        return Err(Fail::not_a_book());
    }
    Ok(it)
}

/// The table of contents as a flat list, a level of depth being two spaces of indentation in the
/// title, as the reader draws it.
fn flatten(entries: &[TocEntry], depth: usize, out: &mut Vec<Value>) {
    for e in entries {
        out.push(json!({"title": format!("{}{}", "  ".repeat(depth), e.title), "href": e.path}));
        flatten(&e.children, depth + 1, out);
    }
}

/// The name of a chapter by its number in the spine, from what [`info`] says: its own entry in the contents, or the last
/// one before it.
pub fn chapter_name(info: &Value, chapter: i64) -> Option<String> {
    let spine = info["spine"].as_array()?;
    let toc = info["toc"].as_array()?;
    let place = |href: &str| spine.iter().position(|s| s.as_str() == Some(href.split('#').next().unwrap_or(href)));
    let at = usize::try_from(chapter).ok()?;
    let named = toc.iter().filter_map(|e| Some((place(e["href"].as_str()?)?, e["title"].as_str()?.trim())));
    let (_, title) = named.filter(|(i, t)| *i <= at && !t.is_empty()).fold(None, |best: Option<(usize, &str)>, x| match best {
        Some(b) if b.0 >= x.0 => Some(b),
        _ => Some(x),
    })?;
    Some(title.to_owned())
}

/// GET /reader/{item}/info: `{spine, toc, words, title, author, language}`.
pub async fn info<H: Hosting>(books: &Books, host: &H, id: &str) -> Result<Value, Fail> {
    let it = book_item(host, id).await?;
    let book = books.get(host, &it).await?;
    // Counting the words reads every chapter: one of two places for such work.
    let info = books.work(move || book.info()).await?;
    let mut toc = Vec::new();
    flatten(&info.toc, 0, &mut toc);
    let title = if info.title.trim().is_empty() { it.title.clone() } else { info.title.clone() };
    Ok(json!({
        "spine": info.spine,
        "toc": toc,
        "words": info.words,
        "title": title,
        "author": info.author,
        "language": info.language,
    }))
}

/// GET /reader/{item}/pages/{n}: a book of text has no page pictures (WM4016).
pub async fn page<H: Hosting>(host: &H, id: &str) -> Result<Value, Fail> {
    book_item(host, id).await?;
    Err(Fail::not_for_books())
}

/// What `readerChapter?path=` answers: a chapter's HTML, or a picture or font of the book by its path (a chapter names
/// them `wkres:<path>`, so nothing is put inline and nothing is left out of a chapter for its size).
#[derive(Debug)]
pub enum Document {
    Html(String),
    Resource(&'static str, Vec<u8>),
}

/// GET /reader/{item}/chapter?path=: a chapter, or else a resource of the book.
pub async fn document<H: Hosting>(books: &Books, host: &H, id: &str, path: &str) -> Result<Document, Fail> {
    if path.is_empty() || path.len() > 4096 {
        return Err(Fail::bad("path is missing"));
    }
    let it = book_item(host, id).await?;
    let book = books.get(host, &it).await?;
    let path = path.to_owned();
    let found = tokio::task::spawn_blocking(move || match book.chapter(&path) {
        Ok(h) => Ok(Document::Html(h)),
        Err(witty_ebook::Error::NotFound) => book.resource(&path).map(|(m, d)| Document::Resource(m, d)),
        Err(e) => Err(e),
    })
    .await
    .map_err(Fail::failed)?
    .map_err(|e| Fail::of_book(&e))?;
    if let Document::Html(h) = &found
        && h.len() > MOST_CHAPTER
    {
        return Err(Fail::new(422, "locked", "this chapter is too large to show"));
    }
    Ok(found)
}

/// GET /reader/{item}/search?q=: `{hits}`, at most [`MOST_HITS`].
pub async fn search<H: Hosting>(books: &Books, host: &H, id: &str, q: &str) -> Result<Value, Fail> {
    let it = book_item(host, id).await?;
    let q: String = q.trim().chars().take(MOST_QUESTION).collect();
    if q.is_empty() {
        return Ok(json!({"hits": []}));
    }
    let book = books.get(host, &it).await?;
    let hits = books.work(move || book.search(&q, MOST_HITS)).await?;
    let hits: Vec<Value> = hits
        .into_iter()
        .take(MOST_HITS)
        .map(|h| json!({"chapter": h.chapter, "snippet": h.snippet, "quote": h.quote, "prefix": h.prefix}))
        .collect();
    Ok(json!({"hits": hits}))
}
