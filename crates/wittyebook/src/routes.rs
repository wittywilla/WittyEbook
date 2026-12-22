// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's routes (`api.json`). The host's own four (info, page, chapter, search: `x-witty-auth:
//! host`) open a book for a reader; the person's (notes, their place, settings, definitions) are called by the
//! reader's view with `witty.call`, as the person looking at it.

use crate::books::Books;
use crate::define::{self, Cache, Dictionary, Online};
use crate::host::{ClientHost, Hosting};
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
    web::{IntoResponse, Path, Query, Response, Router, StatusCode, get, header, put},
};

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
    /// The bookshelves people have open.
    pub shelves: Shelves,
}

impl App {
    /// An app over the module's data folder.
    pub fn new(state: State) -> Self {
        let cache = state.cache_dir();
        Self { state, books: Books::new(cache), words: Cache::default(), shelves: Shelves::default() }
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
    Ok(json!({"place": app.state.db()?.place(&who.id, item)?}))
}

/// PUT /reader/{item}/place: the reader keeps where the person is.
pub async fn do_put_place<H: Hosting>(app: &App, host: &H, who: &Who, item: &str, body: &[u8]) -> Result<Value, Fail> {
    let item = notes::item_id(item)?;
    let place: Place = serde_json::from_slice(body).ok().filter(Place::fits).ok_or_else(|| Fail::bad("that isn't a place in a book"))?;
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
        .route("/reader/{item}/place", get(get_place).put(put_place))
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
