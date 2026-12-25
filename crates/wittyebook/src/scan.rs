// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the server's scan asks of the module: which files are books it reads, what a book says about
//! itself (read from the start of the file, never the whole of it), and the cover a book carries,
//! which becomes the item's poster.

use crate::books::{Books, book_file};
use crate::formats::{BOOK_KIND, format_of, stem};
use crate::host::{FileId, HostSource, Hosting, Put};
use crate::model::Fail;
use serde_json::Value;
use witty::module::{Describe, Described, Identified, Identify};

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
    let d = witty_ebook::describe::describe(&d);
    Ok(Described { title: d.title, year: d.year, fields: d.fields })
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
    let Some((file, _)) = book_file(&it).filter(|_| it.kind == BOOK_KIND) else { return Ok(Cover::NotMine) };
    if it.has_poster {
        return Ok(Cover::HasPoster);
    }
    let (name, size) = (file.name.clone(), file.size);
    if books.noted.hopeless(&it.id, size) {
        return Ok(Cover::None);
    }
    let say = |reason: &str, hopeless: bool| books.noted.warn(&it.id, &name, size, reason, hopeless);
    let book = match books.get(host, &it).await {
        Ok(b) => b,
        Err(f) if f.status < 500 => {
            // Only a book that is wrong in itself stays wrong; a busy or missing one is tried again.
            say(&f.message, f.status == 422);
            return Ok(Cover::None);
        }
        Err(f) => return Err(f),
    };
    // Any size the book holds is read; one the server doesn't take as it is is drawn again to fit.
    let fitted = books
        .work(move || {
            let cover = book.cover(witty_ebook::limits::MAX_RESOURCE).ok_or("the book carries no cover picture that can be read")?;
            crate::cover::fit(cover.mime, cover.data).ok_or("its cover picture can't be drawn, or made small enough")
        })
        .await?;
    let (mime, data) = match fitted {
        Ok(f) => f,
        Err(reason) => {
            say(reason, true);
            return Ok(Cover::None);
        }
    };
    Ok(match host.put_poster(id, mime, data).await? {
        Put::Done => Cover::Set,
        Put::Kept => Cover::Kept,
        Put::Refused => {
            say("the server refused the picture", false);
            Cover::Refused
        }
    })
}

/// An item event: a book that was added or changed gets its cover.
pub async fn on_item<H: Hosting>(books: &Books, host: &H, data: &Value) -> Result<Cover, Fail> {
    let Some(id) = data.get("item").and_then(Value::as_str).filter(|i| !i.is_empty()) else { return Ok(Cover::NotMine) };
    if data.get("kind").and_then(Value::as_str).is_some_and(|k| k != BOOK_KIND && k != "video") {
        return Ok(Cover::NotMine);
    }
    cover(books, host, id).await
}
