// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's notes as WittyInk's file of notes (docs/FORMAT.md there): `notes.json` for one book, the shared
//! feature that WittyInk's "Your notes" page asks, and what `exportKept` and `importKept` carry. Everything is the
//! notes of the person who asks, on books the server lets them open at that moment; anything else is nothing found.

use crate::model::Fail;
use crate::sources::{Fut, Library, Shelves, Viewer, book_of};
use crate::store::Db;
use crate::{shelf, this};
use serde_json::{Map, Value, json};
use witty_ink::file::{self, Book, File, Fingerprint, Known, MOST_FILE};
use witty_ink::markdown::{self, Meanings};
use witty_ink::notes::{COLOURS, Note};
use witty_ink::shared::{Add, Added, List, Listed, Remove, part};

/// The most an `importKept` request may be.
pub const MOST_KEPT: usize = 32 << 20;

/// Which copy of a book a person has, from the bytes of its file.
pub trait Copies: Send + Sync {
    /// The sum of the item's file. None: it couldn't be read, or not in time.
    fn print<'a>(&'a self, item: &'a str) -> Fut<'a, Option<Fingerprint>>;
}

/// What each highlight colour means to the person, by the colour's name.
pub fn meanings<'a>(ink: impl IntoIterator<Item = (&'a String, &'a Value)>) -> Meanings {
    let ink: Map<String, Value> = ink.into_iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let of = |name: &str| {
        let key = format!("meaning{}{}", name[..1].to_uppercase(), &name[1..]);
        ink.get(&key).and_then(Value::as_str).map(str::trim).filter(|m| !m.is_empty()).map(str::to_owned)
    };
    COLOURS.iter().filter_map(|(n, _)| of(n).map(|m| ((*n).to_owned(), m))).collect()
}

/// The book the person may open. Nothing found when they may not, or it isn't one this module reads.
async fn opened(lib: &dyn Library, item: &str) -> Result<shelf::Book, Fail> {
    let it = lib.get(item).await.map_err(|p| Fail::from_host(&p))?;
    let book = book_of(&it);
    if book.format.is_none() { Err(Fail::not_found()) } else { Ok(book) }
}

fn as_book(b: &shelf::Book) -> Book {
    Book { title: b.title.clone(), author: b.by(), year: b.year, format: b.format.unwrap_or_default().into(), ..Book::default() }
}

fn known(b: &shelf::Book) -> Known {
    Known { id: b.id.clone(), title: b.title.clone(), author: b.by(), size: b.size.max(0) as u64, sha256: None }
}

/// Keeps what a file has on a book: the notes that are new, and a newer place.
fn keep(db: &Db, user: &str, item: &str, book: Book) -> Result<usize, Fail> {
    let added = db.add_new(user, item, book.notes)?;
    if let Some(p) = book.place {
        db.bring_place(user, item, &p)?;
    }
    Ok(added)
}

/// GET /reader/{item}/notes.json: everything the person has on the book: the file's name and its text.
pub async fn save_file(
    db: &Db,
    lib: &dyn Library,
    copies: &dyn Copies,
    meanings: Meanings,
    user: &str,
    item: &str,
) -> Result<(String, String), Fail> {
    let b = opened(lib, item).await?;
    let book = Book {
        fingerprint: copies.print(&b.id).await,
        place: db.ink_place(user, &b.id)?,
        notes: db.ink_notes(user, &b.id)?,
        ..as_book(&b)
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let text = File::new(now, meanings, vec![book]).write();
    if text.len() > MOST_FILE {
        return Err(Fail::bad("there is more handwriting on this book than one file holds"));
    }
    Ok((markdown::file_name(&b.title, "json"), text))
}

/// POST /reader/{item}/notes.json: adds the notes of a file to this book, when they are of this book.
pub async fn add_file(db: &Db, lib: &dyn Library, copies: &dyn Copies, user: &str, item: &str, body: &[u8]) -> Result<Value, Fail> {
    let (file, _) = File::read(body).map_err(|e| Fail::bad(e.to_string()))?;
    let b = opened(lib, item).await?;
    let mut have = known(&b);
    if file.books.iter().any(|f| !file::candidates(f, std::slice::from_ref(&have)).is_empty()) {
        have.sha256 = copies.print(&b.id).await.map(|f| f.sha256);
    }
    let shelf = [have];
    let mine: Vec<Book> = file.books.into_iter().filter(|f| file::find(f, &shelf).is_some()).collect();
    if mine.is_empty() {
        return Err(Fail::bad("this file has no notes on this book"));
    }
    let mut added = 0;
    for f in mine {
        added += keep(db, user, &b.id, f)?;
    }
    Ok(json!({"added": added}))
}

/// `list`: the person's notes in every book they may open, by title.
pub async fn shared_list(
    db: &Db,
    shelves: &Shelves,
    lib: &dyn Library,
    copies: &dyn Copies,
    who: &Viewer,
    ask: &List,
) -> Result<Listed, Fail> {
    let noted: std::collections::HashSet<String> = db.noted(&who.id)?.into_iter().collect();
    if noted.is_empty() {
        return Ok(Listed::default());
    }
    let all = shelves.books(lib, who, "").await?;
    let mut of: Vec<&shelf::Book> = all.iter().filter(|b| noted.contains(&b.id) && (ask.item.is_empty() || b.id == ask.item)).collect();
    of.sort_by_cached_key(|b| (b.title.to_lowercase(), b.id.clone()));
    let mut books = Vec::new();
    for b in of {
        let mut notes = db.ink_notes(&who.id, &b.id)?;
        if !ask.full {
            notes.retain(|n| n.kind != "ink");
            notes.iter_mut().for_each(|n: &mut Note| n.data.clear());
        }
        if !notes.is_empty() {
            books.push(Book { item: b.id.clone(), notes, ..as_book(b) });
        }
    }
    let mut listed = part(books, ask.from);
    if ask.full {
        for book in &mut listed.books {
            book.place = db.ink_place(&who.id, &book.item)?;
            book.fingerprint = copies.print(&book.item).await;
        }
    }
    Ok(listed)
}

/// `remove`: one of the person's notes.
pub async fn shared_remove(db: &Db, lib: &dyn Library, who: &Viewer, ask: &Remove) -> Result<(), Fail> {
    let b = opened(lib, &ask.item).await?;
    this::remove_note(db, &who.id, &b.id, ask.id)
}

/// The most books of the same size whose sums are made to find one.
const MOST_ALIKE: usize = 8;

/// `add`: a book out of a file goes with the person's own copy of it.
pub async fn shared_add(db: &Db, shelves: &Shelves, lib: &dyn Library, copies: &dyn Copies, who: &Viewer, ask: Add) -> Result<Added, Fail> {
    let mut book = ask.book;
    book.tidy();
    let all = shelves.books(lib, who, "").await?;
    let mut have: Vec<Known> = all.iter().filter(|b| book.format.is_empty() || b.format == Some(book.format.as_str())).map(known).collect();
    let alike: Vec<String> = file::candidates(&book, &have).into_iter().take(MOST_ALIKE).map(|k| k.id.clone()).collect();
    for id in alike {
        let print = copies.print(&id).await;
        if let Some(k) = have.iter_mut().find(|k| k.id == id) {
            k.sha256 = print.map(|f| f.sha256);
        }
    }
    let Some(id) = file::find(&book, &have).map(|(k, _)| k.id.clone()) else { return Ok(Added::default()) };
    // The list is a moment old: the server says again whether they may open this one.
    lib.get(&id).await.map_err(|p| Fail::from_host(&p))?;
    Ok(Added { found: true, added: keep(db, &who.id, &id, book)? })
}

/// An entry's id for `exportKept`: what makes a note the same one, as text.
fn entry(n: &Note) -> Value {
    let id: String = n.key().iter().take(16).map(|b| format!("{b:02x}")).collect();
    let at = witty::Timestamp::from_second(n.created).map(|t| t.to_string()).unwrap_or_default();
    let mut v = json!(Note { id: 0, ..n.clone() });
    v["id"] = json!(id);
    v["at"] = json!(at);
    v
}

/// GET /kept: what the person keeps, of the books they may open now.
pub async fn export_kept(db: &Db, lib: &dyn Library, user: &str) -> Result<Value, Fail> {
    let mut items = Map::new();
    for id in db.noted(user)? {
        if lib.get(&id).await.is_err() {
            continue;
        }
        let (marks, notes): (Vec<Note>, Vec<Note>) = db.ink_notes(user, &id)?.into_iter().partition(|n| n.kind == "bookmark");
        let mut item =
            json!({"bookmarks": marks.iter().map(entry).collect::<Vec<_>>(), "notes": notes.iter().map(entry).collect::<Vec<_>>()});
        if let Some(p) = db.ink_place(user, &id)? {
            item["reading"] = json!(p);
        }
        items.insert(id, item);
    }
    Ok(json!({"items": items}))
}

/// POST /kept: takes in what was exported. A book the person may not open gets nothing.
pub async fn import_kept(db: &Db, lib: &dyn Library, user: &str, body: &[u8]) -> Result<Value, Fail> {
    let bad = || Fail::bad("that isn't a document of notes");
    let doc: Value = (body.len() <= MOST_KEPT).then(|| serde_json::from_slice(body).ok()).flatten().ok_or_else(bad)?;
    let mut taken = 0;
    for (id, item) in doc.get("items").and_then(Value::as_object).ok_or_else(bad)? {
        if opened(lib, id).await.is_err() {
            continue;
        }
        let list = |name: &str| item.get(name).and_then(Value::as_array).cloned().unwrap_or_default();
        let notes = list("bookmarks").into_iter().chain(list("notes")).filter_map(|mut v| {
            // The id of an entry is text; a note's own number is this database's.
            v.as_object_mut()?.remove("id");
            serde_json::from_value::<Note>(v).ok()
        });
        let book = Book {
            notes: notes.collect(),
            place: item.get("reading").and_then(|p| serde_json::from_value(p.clone()).ok()),
            ..Book::default()
        };
        taken += keep(db, user, id, book)?;
    }
    Ok(json!({"taken": taken}))
}
