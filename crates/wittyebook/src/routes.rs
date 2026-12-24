// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's routes (`api.json`). The host's own four (info, page, chapter, search: `x-witty-auth:
//! host`) open a book for a reader; the person's (notes, their place, settings, definitions) are called by the
//! reader's view with `witty.call`, as the person looking at it.

use crate::books::Books;
use crate::define::{self, Cache, Dictionary, Online};
use crate::files;
use crate::host::{ClientHost, FileId, Hosting, Person};
use crate::model::{Fail, Who};
use crate::places::Place;
use crate::sources::Shelves;
use crate::state::State;
use crate::{export, notes, prefs, reader, this};
use bytes::Bytes;
use serde_json::{Value, json};
use std::sync::Arc;
use witty::{
    Cx,
    web::{BodyStream, IntoResponse, Path, Query, Response, Router, StatusCode, get, header, put},
};
use witty_ebook::MAX_READ;

/// Every route, as `api.json` names them: the method, the path and the operation.
#[cfg(test)]
pub const ROUTES: &[(&str, &str, &str)] = &[
    ("GET", "/reader/{item}/info", "readerInfo"),
    ("GET", "/reader/{item}/pages/{n}", "readerPage"),
    ("GET", "/reader/{item}/chapter", "readerChapter"),
    ("GET", "/reader/{item}/search", "readerSearch"),
    ("GET", "/reader/{item}/annotations", "listAnnotations"),
    ("POST", "/reader/{item}/annotations", "addAnnotation"),
    ("PUT", "/reader/{item}/annotations/{id}", "updateAnnotation"),
    ("DELETE", "/reader/{item}/annotations/{id}", "removeAnnotation"),
    ("GET", "/reader/{item}/notes.md", "exportNotes"),
    ("GET", "/kept", "exportKept"),
    ("POST", "/kept", "importKept"),
    ("GET", "/reader/{item}/notes.json", "saveNotesFile"),
    ("POST", "/reader/{item}/notes.json", "addNotesFile"),
    ("GET", "/reader/{item}/place", "getPlace"),
    ("PUT", "/reader/{item}/place", "putPlace"),
    ("GET", "/reader/settings", "getReaderSettings"),
    ("PUT", "/reader/settings", "putReaderSettings"),
    ("GET", "/reader/define", "define"),
];

/// What the routes share.
pub struct App {
    /// The data folder and its database.
    pub state: State,
    /// The books that are open.
    pub books: Books,
    /// What the dictionary said lately.
    pub words: Cache,
    /// Sums of books' files.
    pub prints: Prints,
    /// The bookshelves people have open.
    pub shelves: Shelves,
}

impl App {
    /// An app over the module's data folder.
    pub fn new(state: State) -> Self {
        let cache = state.cache_dir();
        let mut books = Books::new(cache);
        books.noted = crate::noted::Noted::new(witty::data());
        Self { state, books, words: Cache::default(), shelves: Shelves::default(), prints: Prints::default() }
    }
}

/// Who is asking, from what the host said with the call.
pub fn who(cx: &Cx) -> Result<Who, Fail> {
    who_of(cx.person())
}

/// [`who`], for a person the host named. A profile that may not read is given nothing, as on the shelf.
pub fn who_of(person: Option<&witty::module::Person>) -> Result<Who, Fail> {
    let p = person.filter(|p| !p.id.is_empty()).ok_or_else(|| Fail::new(401, "EBOOK401", "sign in first"))?;
    if p.kinds_off.contains(&witty::module::PersonKindsOff::Read) {
        return Err(Fail::not_found());
    }
    Ok(Who { id: p.id.clone() })
}

/// The server, as the module and as the person who asked.
pub fn host(cx: &Cx) -> ClientHost {
    ClientHost { module: cx.host_as_module().clone(), person: cx.host().clone() }
}

/// An answer in JSON that nobody keeps.
fn reply(status: u16, v: &Value) -> Response {
    let body = serde_json::to_vec(v).unwrap_or_default();
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    (status, [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], body).into_response()
}

/// A chapter, as the host passes it on to the reader's view.
fn html(body: String) -> Response {
    let h = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (StatusCode::OK, h, body).into_response()
}

/// The first value of a query's parameter.
fn first<'a>(q: &'a [(String, String)], name: &str) -> &'a str {
    q.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v.as_str())
}

type AppState = witty::web::State<Arc<App>>;
type Params = Query<Vec<(String, String)>>;

async fn reader_info(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>) -> Result<Response, Fail> {
    Ok(reply(200, &reader::info(&app.books, &host(&cx), &item).await?))
}

async fn reader_page(cx: Cx, Path((item, _n)): Path<(String, String)>) -> Result<Response, Fail> {
    Ok(reply(200, &reader::page(&host(&cx), &item).await?))
}

async fn reader_chapter(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>, Query(q): Params) -> Result<Response, Fail> {
    Ok(match reader::document(&app.books, &host(&cx), &item, first(&q, "path")).await? {
        reader::Document::Html(h) => html(h),
        reader::Document::Resource(mime, bytes) => {
            let h = [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-store"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")];
            (StatusCode::OK, h, bytes).into_response()
        }
    })
}

async fn reader_search(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>, Query(q): Params) -> Result<Response, Fail> {
    Ok(reply(200, &reader::search(&app.books, &host(&cx), &item, first(&q, "q")).await?))
}

async fn list_annotations(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>) -> Result<Response, Fail> {
    let who = who(&cx)?;
    Ok(reply(200, &notes::list(&host(&cx), &*app.state.db()?, &who, &item).await?))
}

async fn add_annotation(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>, body: Bytes) -> Result<Response, Fail> {
    let who = who(&cx)?;
    Ok(reply(201, &notes::add(&host(&cx), &*app.state.db()?, &who, &item, &body).await?))
}

async fn update_annotation(
    witty::web::State(app): AppState,
    cx: Cx,
    Path((item, id)): Path<(String, String)>,
    body: Bytes,
) -> Result<Response, Fail> {
    let who = who(&cx)?;
    Ok(reply(200, &notes::update(&host(&cx), &*app.state.db()?, &who, &item, &id, &body).await?))
}

async fn delete_annotation(witty::web::State(app): AppState, cx: Cx, Path((item, id)): Path<(String, String)>) -> Result<Response, Fail> {
    let who = who(&cx)?;
    Ok(reply(200, &notes::remove(&host(&cx), &*app.state.db()?, &who, &item, &id).await?))
}

/// GET /reader/{item}/notes.md: the person's notes in the book as Markdown, under the names of its chapters.
pub async fn do_export<H: Hosting>(app: &App, host: &H, who: &Who, item: &str) -> Result<(String, String), Fail> {
    let item = notes::item_id(item)?;
    host.visible(item).await?;
    let marks = this::marks(&app.state, &who.id, item)?;
    // A book that can't be opened any more still gives its notes, under the chapters' numbers.
    let info = reader::info(&app.books, host, item).await.unwrap_or_default();
    let said = |name: &str| info[name].as_str().unwrap_or_default().to_owned();
    let title = match said("title") {
        t if t.is_empty() => host.item(item).await?.title,
        t => t,
    };
    let text =
        export::markdown(&title, &said("author"), &marks, |c| reader::chapter_name(&info, c).unwrap_or_else(|| this::chapter_words(c)));
    Ok((export::file_name(&title), text))
}

async fn export_notes(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>) -> Result<Response, Fail> {
    let (name, text) = do_export(&app, &host(&cx), &who(&cx)?, &item).await?;
    let ascii: String = name.chars().map(|c| if c.is_ascii_graphic() && !matches!(c, '"' | '\\') || c == ' ' { c } else { '_' }).collect();
    let as_file = format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{}", crate::sources::escape(&name));
    let h = [
        (header::CONTENT_TYPE, "text/markdown; charset=utf-8".to_owned()),
        (header::CONTENT_DISPOSITION, as_file),
        (header::CACHE_CONTROL, "no-store".to_owned()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
    ];
    Ok((StatusCode::OK, h, text).into_response())
}

/// GET /reader/{item}/place: where the person is in the book.
pub async fn do_get_place<H: Hosting>(app: &App, host: &H, who: &Who, item: &str) -> Result<Value, Fail> {
    let item = notes::item_id(item)?;
    host.visible(item).await?;
    Ok(app.state.db()?.place(&who.id, item)?.map_or_else(|| json!({}), |p| json!({"place": p})))
}

/// A place a reader sent. An object only: a list would be read as one too, the start of the book.
pub fn place_of(body: &[u8]) -> Option<Place> {
    let sent: serde_json::Map<String, Value> = serde_json::from_slice(body).ok()?;
    serde_json::from_value(Value::Object(sent)).ok().filter(Place::fits)
}

/// PUT /reader/{item}/place: the reader keeps where the person is.
pub async fn do_put_place<H: Hosting>(app: &App, host: &H, who: &Who, item: &str, body: &[u8]) -> Result<Value, Fail> {
    let item = notes::item_id(item)?;
    let place = place_of(body).ok_or_else(|| Fail::bad("that isn't a place in a book"))?;
    host.visible(item).await?;
    app.state.db()?.put_place(&who.id, item, &place)?;
    Ok(json!({}))
}

async fn get_place(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>) -> Result<Response, Fail> {
    Ok(reply(200, &do_get_place(&app, &host(&cx), &who(&cx)?, &item).await?))
}

async fn put_place(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>, body: Bytes) -> Result<Response, Fail> {
    Ok(reply(200, &do_put_place(&app, &host(&cx), &who(&cx)?, &item, &body).await?))
}

async fn get_reader_settings(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Fail> {
    let who = who(&cx)?;
    Ok(reply(200, &prefs::get(&host(&cx), &*app.state.db()?, &who).await?))
}

async fn put_reader_settings(witty::web::State(app): AppState, cx: Cx, body: Bytes) -> Result<Response, Fail> {
    let who = who(&cx)?;
    Ok(reply(200, &prefs::put(&host(&cx), &*app.state.db()?, &who, &body).await?))
}

/// GET /reader/define?word=
pub async fn do_define<H: Hosting, D: Dictionary>(host: &H, dict: &D, words: &Cache, word: &str) -> Result<Value, Fail> {
    define::define(dict, words, define::dictionary_on(host).await, word).await
}

async fn define_word(witty::web::State(app): AppState, cx: Cx, Query(q): Params) -> Result<Response, Fail> {
    who(&cx)?;
    Ok(reply(200, &do_define(&host(&cx), &Online, &app.words, first(&q, "word")).await?))
}

/// The largest file that is summed, and how long that may take.
const MOST_SUMMED: u64 = 512 << 20;
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(15);

/// Sums made already, by item and size.
pub type Prints = std::sync::Mutex<std::collections::HashMap<(String, u64), String>>;

/// Which copy of a book the person has: its file's sum, made from what the server gives them.
pub struct Summed<'a> {
    host: ClientHost,
    prints: &'a Prints,
}

/// The sums, asked as the person the call is for.
pub fn copies<'a>(app: &'a App, cx: &Cx) -> Summed<'a> {
    Summed { host: host(cx), prints: &app.prints }
}

impl files::Copies for Summed<'_> {
    fn print<'a>(&'a self, item: &'a str) -> crate::sources::Fut<'a, Option<witty_ink::file::Fingerprint>> {
        Box::pin(async move {
            use sha2::{Digest, Sha256};
            let it = self.host.item(item).await.ok()?;
            let file = it.files.iter().find(|f| crate::formats::id_of(&f.name).is_some()).or_else(|| it.files.first())?;
            let key = (item.to_owned(), file.size);
            let done = |sha256: String| Some(witty_ink::file::Fingerprint { sha256, size: key.1 });
            if let Some(sum) = self.prints.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key).cloned() {
                return done(sum);
            }
            if file.size > MOST_SUMMED {
                return None;
            }
            let id = FileId { item: it.id.clone(), index: file.index, scan: None };
            let (mut sum, mut at, until) = (Sha256::new(), 0, std::time::Instant::now() + PATIENCE);
            while at < file.size {
                let part = self.host.read(&id, at, (file.size - at).min(MAX_READ as u64)).await.ok()?;
                if part.is_empty() || std::time::Instant::now() > until {
                    return None;
                }
                sum.update(&part);
                at += part.len() as u64;
            }
            let text: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
            self.prints.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key.clone(), text.clone());
            done(text)
        })
    }
}

/// An answer that is saved as a file.
fn as_file((name, text): (String, String), mime: &str) -> Response {
    let ascii: String = name.chars().map(|c| if c.is_ascii_graphic() && !matches!(c, '"' | '\\') || c == ' ' { c } else { '_' }).collect();
    let h = [
        (header::CONTENT_TYPE, mime.to_owned()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{}", crate::sources::escape(&name))),
        (header::CACHE_CONTROL, "no-store".to_owned()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
    ];
    (StatusCode::OK, h, text).into_response()
}

/// A body read by its pieces, one byte past `most` at the most, which is then refused.
async fn collect(mut body: BodyStream, most: usize) -> Result<Vec<u8>, Fail> {
    let mut all = Vec::new();
    while all.len() <= most
        && let Some(piece) = body.next().await
    {
        all.extend_from_slice(&piece.map_err(|_| Fail::bad("the file didn't arrive whole"))?);
    }
    if all.len() > most {
        return Err(Fail::bad("this file is too large to be notes"));
    }
    Ok(all)
}

async fn save_notes_file(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>) -> Result<Response, Fail> {
    let me = who(&cx)?;
    let db = app.state.db()?;
    let meanings = files::meanings(witty_ink::fetch(&Person(cx.host())).await.iter().flatten());
    let answer = files::save_file(&db, cx.host(), &copies(&app, &cx), meanings, &me.id, &item).await?;
    Ok(as_file(answer, "application/json"))
}

async fn add_notes_file(witty::web::State(app): AppState, cx: Cx, Path(item): Path<String>, body: BodyStream) -> Result<Response, Fail> {
    let me = who(&cx)?;
    let text = collect(body, witty_ink::file::MOST_FILE).await?;
    let db = app.state.db()?;
    Ok(reply(200, &files::add_file(&db, cx.host(), &copies(&app, &cx), &me.id, &item, &text).await?))
}

async fn export_kept(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Fail> {
    let me = who(&cx)?;
    let db = app.state.db()?;
    Ok(reply(200, &files::export_kept(&db, cx.host(), &me.id).await?))
}

async fn import_kept(witty::web::State(app): AppState, cx: Cx, body: BodyStream) -> Result<Response, Fail> {
    let me = who(&cx)?;
    let text = collect(body, files::MOST_KEPT).await?;
    let db = app.state.db()?;
    Ok(reply(200, &files::import_kept(&db, cx.host(), &me.id, &text).await?))
}

/// The routes, over the module's state.
pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/reader/{item}/info", get(reader_info))
        .route("/reader/{item}/pages/{n}", get(reader_page))
        .route("/reader/{item}/chapter", get(reader_chapter))
        .route("/reader/{item}/search", get(reader_search))
        .route("/reader/{item}/annotations", get(list_annotations).post(add_annotation))
        .route("/reader/{item}/annotations/{id}", put(update_annotation).delete(delete_annotation))
        .route("/reader/{item}/notes.md", get(export_notes))
        .route("/reader/{item}/notes.json", get(save_notes_file).post(add_notes_file))
        .route("/reader/{item}/place", get(get_place).put(put_place))
        .route("/kept", get(export_kept).post(import_kept))
        .route("/reader/settings", get(get_reader_settings).put(put_reader_settings))
        .route("/reader/define", get(define_word))
        .with_state(app)
}

#[cfg(test)]
mod who_tests {
    use super::*;

    #[test]
    fn a_profile_that_may_not_read_is_refused() {
        let person = |off: serde_json::Value| {
            serde_json::from_value::<witty::module::Person>(
                json!({"id": "7", "name": "A", "admin": false, "limited": true, "kindsOff": off}),
            )
            .unwrap()
        };
        assert_eq!(who_of(None).unwrap_err().status, 401);
        assert_eq!(who_of(Some(&person(json!(["read"])))).unwrap_err().status, 404);
        assert_eq!(who_of(Some(&person(json!(["game"])))).unwrap().id, "7");
    }
}
