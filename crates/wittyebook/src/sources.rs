// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The bookshelf's pages (`screens.json`): the sources they are drawn from and the commands their
//! buttons run. Every app draws these pages itself, from the same rows.
//!
//! A source asks the host as the person the page is for, so a book they may not see is never in an
//! answer, a count or a cover. Nobody, and a profile that may not read, is given nothing at all.

use crate::model::Fail;
use crate::places::Place;
use crate::routes::App;
use crate::shelf::{self, Ask, Book, By, Group, NONE, Reading, Seen, Sort};
use crate::state::State;
use crate::this::{self, MODULE};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use witty::{
    Answer, Cx, HostClient, Problem,
    host::{GetItemParams, HistoryPut, Item, ItemPage, ListItemsParams},
    module::{CommandRequest, PersonKindsOff, SourceAnswer, SourceRequest},
};

/// The sources, by the names `screens.json` gives them after the module's.
pub const SOURCES: &[&str] = &["books", "groups", "book", "about", "facts", "notes"];
/// The commands, by the names `screens.json` gives them after the module's.
pub const COMMANDS: &[&str] = &["finish", "unread", "note.remove"];

/// A row of a source.
pub type Row = BTreeMap<String, Value>;
/// A future the host's answers come in, so the host can be a stand-in in tests.
pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the shelf asks of the host, as the person the page is for.
pub trait Library: Send + Sync {
    /// A page of the items the person may see.
    fn list<'a>(&'a self, q: &'a ListItemsParams) -> Fut<'a, Result<ItemPage, Problem>>;
    /// One item, when the person may see it.
    fn get<'a>(&'a self, id: &'a str) -> Fut<'a, Result<Item, Problem>>;
    /// Tells the host's own history that the person finished an item, or hasn't read it.
    fn mark<'a>(&'a self, item: &'a str, person: &'a str, done: bool) -> Fut<'a, Result<(), Problem>>;
}

impl Library for HostClient {
    fn list<'a>(&'a self, q: &'a ListItemsParams) -> Fut<'a, Result<ItemPage, Problem>> {
        Box::pin(self.list_items(q))
    }

    fn get<'a>(&'a self, id: &'a str) -> Fut<'a, Result<Item, Problem>> {
        Box::pin(async move { self.get_item(id, &GetItemParams::default()).await })
    }

    fn mark<'a>(&'a self, item: &'a str, person: &'a str, done: bool) -> Fut<'a, Result<(), Problem>> {
        let body = HistoryPut { person: person.to_owned(), position: (!done).then_some(0.0), done: Some(done) };
        Box::pin(async move { self.put_history(item, &body).await })
    }
}

/// Who a page is for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Viewer {
    /// The account's id.
    pub id: String,
    /// The profile has limits: what it may see can be changed from one moment to the next.
    pub limited: bool,
}

/// The person behind a call. None: nobody, or a profile that may not read, which are given nothing.
pub fn viewer(cx: &Cx) -> Option<Viewer> {
    let p = cx.person()?;
    if p.id.is_empty() || p.kinds_off.contains(&PersonKindsOff::Read) {
        return None;
    }
    Some(Viewer { id: p.id.clone(), limited: p.limited })
}

// ---------------------------------------------------------------- the books

/// How long a person's list of books is used again: a page asks several sources at once, and more as it scrolls.
const KEPT: Duration = Duration::from_secs(30);
/// The same for a profile with limits, which an administrator may change at any moment.
const KEPT_LIMITED: Duration = Duration::from_secs(3);
/// How many lists are kept.
const MOST_KEPT: usize = 4;
/// How many items the host gives at once.
const PAGE: i64 = 500;
/// The most items that are looked at.
const MOST: usize = 50_000;

struct Kept {
    who: Viewer,
    library: String,
    at: Instant,
    books: Arc<Vec<Book>>,
}

/// The lists of books of the people who looked at a shelf lately.
#[derive(Default)]
pub struct Shelves {
    kept: Mutex<Vec<Kept>>,
    /// One list is made at a time, so the sources of one page share it.
    making: tokio::sync::Mutex<()>,
    /// The host doesn't let the module see what people finished: it is not asked again.
    no_history: AtomicBool,
}

impl Shelves {
    fn kept(&self) -> std::sync::MutexGuard<'_, Vec<Kept>> {
        self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Forgets every list: a library changed.
    pub fn clear(&self) {
        self.kept().clear();
    }

    fn find(&self, who: &Viewer, library: &str) -> Option<Arc<Vec<Book>>> {
        let mut kept = self.kept();
        kept.retain(|k| k.at.elapsed() < if k.who.limited { KEPT_LIMITED } else { KEPT });
        kept.iter().find(|k| &k.who == who && k.library == library).map(|k| k.books.clone())
    }

    /// The module's books the person may see, of one library or of every one ("").
    pub async fn books(&self, host: &dyn Library, who: &Viewer, library: &str) -> Result<Arc<Vec<Book>>, Fail> {
        if let Some(b) = self.find(who, library) {
            return Ok(b);
        }
        let _one = self.making.lock().await;
        if let Some(b) = self.find(who, library) {
            return Ok(b);
        }
        let books = Arc::new(self.read(host, who, library).await?);
        let mut kept = self.kept();
        kept.retain(|k| k.who.id != who.id || k.library != library);
        if kept.len() >= MOST_KEPT {
            kept.remove(0);
        }
        kept.push(Kept { who: who.clone(), library: library.to_owned(), at: Instant::now(), books: books.clone() });
        Ok(books)
    }

    async fn read(&self, host: &dyn Library, who: &Viewer, library: &str) -> Result<Vec<Book>, Fail> {
        let mut q = ListItemsParams {
            library: Some(library.to_owned()).filter(|l| !l.is_empty()),
            library_kind: Some("books".into()),
            limit: Some(PAGE),
            watched_by: (!self.no_history.load(Relaxed)).then(|| who.id.clone()),
            ..Default::default()
        };
        let (mut out, mut looked) = (vec![], 0);
        loop {
            let page = match host.list(&q).await {
                Ok(p) => p,
                // Without the permission to see what people finished, the shelf knows only what its own reader kept.
                Err(p) if p.status == 403 && q.watched_by.is_some() => {
                    self.no_history.store(true, Relaxed);
                    q.watched_by = None;
                    continue;
                }
                Err(p) => return Err(Fail::from_host(&p)),
            };
            looked += page.items.len();
            out.extend(page.items.iter().filter(|i| this::KINDS.contains(&i.kind.as_str())).map(book_of).filter(|b| b.format.is_some()));
            match page.next {
                Some(next) if looked < MOST && q.cursor.as_ref() != Some(&next) => q.cursor = Some(next),
                _ => return Ok(out),
            }
        }
    }
}

/// A book of the shelf, from an item of the host's.
pub(crate) fn book_of(it: &Item) -> Book {
    let field = |name: &str| it.fields.get(&format!("{}.{name}", this::MODULE));
    let read = it.files.iter().find_map(|f| this::format_id(&f.name).or_else(|| this::format_id(&f.path)).map(|id| (f, id)));
    let file = read.map(|(f, _)| f).or_else(|| it.files.first());
    let seen = it.watched.first();
    let mut book = Book {
        id: it.id.clone(),
        library: it.library.clone(),
        title: if it.title.trim().is_empty() { "Untitled".into() } else { it.title.trim().into() },
        year: it.year.filter(|y| *y > 0),
        added: it.added.map_or(0, |t| t.as_second()),
        format: read.map(|(_, id)| id),
        ending: file.and_then(|f| f.name.rfind('.').filter(|&i| i > 0).map(|i| f.name[i..].to_lowercase())).unwrap_or_default(),
        size: file.map_or(0, |f| f.size.max(0)),
        cover: it.pictures.as_ref().and_then(|p| p.poster.clone()).unwrap_or_default(),
        host_done: seen.is_some_and(|w| w.done),
        host_begun: seen.is_some_and(|w| w.position.unwrap_or(0.0) > 0.0),
        host_at: seen.and_then(|w| w.at).map_or(0, |t| t.as_second()),
        host_position: seen.and_then(|w| w.position).filter(|p| p.is_finite() && *p > 0.0).unwrap_or(0.0),
        ..Book::default()
    };
    book.fill(field);
    book
}

// ---------------------------------------------------------------- what is asked

/// A source's parameters, whichever way the page wrote them.
struct Params<'a> {
    all: &'a BTreeMap<String, Value>,
    offset: usize,
    limit: usize,
}

fn word(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().chars().take(300).collect(),
        Some(v @ (Value::Number(_) | Value::Bool(_))) => v.to_string(),
        _ => String::new(),
    }
}

impl<'a> Params<'a> {
    fn of(r: &'a SourceRequest) -> Self {
        let limit = r.limit.filter(|l| *l > 0).unwrap_or(0) as usize;
        let own: usize = word(r.params.get("limit")).parse().unwrap_or(0);
        let limit = if own > 0 && (limit == 0 || own < limit) { own } else { limit };
        Self { all: &r.params, offset: r.cursor.as_deref().and_then(|c| c.parse().ok()).unwrap_or(0), limit }
    }

    fn get(&self, name: &str) -> String {
        word(self.all.get(name))
    }

    /// One of the page's own filters: they come in `filter`, for a source that follows them.
    fn filter(&self, name: &str) -> String {
        word(self.all.get("filter").and_then(|f| f.get(name)))
    }

    /// One page of rows.
    fn page<T>(&self, all: &[T], draw: impl Fn(&T) -> Row) -> SourceAnswer {
        let most = if self.limit == 0 { 200 } else { self.limit.min(200) };
        let end = self.offset.saturating_add(most).min(all.len());
        SourceAnswer {
            items: all.get(self.offset..end).unwrap_or_default().iter().map(draw).collect(),
            next: (end < all.len()).then(|| end.to_string()),
            total: Some(all.len() as i64),
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------- rows

/// Escapes a text for an address's query.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn row(id: &str, kind: &str, title: &str) -> Row {
    [("id", id), ("kind", kind), ("title", title)].map(|(k, v)| (k.to_owned(), json!(v))).into()
}

/// Puts a text in a row, when there is one.
fn put(r: &mut Row, name: &str, text: &str) {
    if !text.is_empty() {
        r.insert(name.to_owned(), json!(text));
    }
}

/// The page about a book.
pub fn book_page(b: &Book) -> String {
    format!("/page/{MODULE}-book?item={}&name={}", escape(&b.id), escape(&b.title))
}

/// The page of a series, an author, a format or a genre.
fn group_page(by: By, key: &str, name: &str, library: &str) -> String {
    let of = if library.is_empty() { String::new() } else { format!("&of={}", escape(library)) };
    format!("/page/{MODULE}-{}?item={}&name={}{of}", by.word(), escape(key), escape(name))
}

/// Where the host opens a book's reader.
fn read_route(b: &Book) -> String {
    format!("/read/{}", escape(&b.id))
}

fn join(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" · ")
}

/// "3 books", "1 book".
fn count(n: usize) -> String {
    format!("{n} {}", if n == 1 { this::NOUN.0 } else { this::NOUN.1 })
}

/// How far, in words: "42%", "Finished" or nothing.
fn how_far(r: Reading) -> String {
    match r {
        Reading::Not => String::new(),
        // Begun is never "0%", and only a finished book is "100%".
        Reading::Begun(share) if share > 0.0 => format!("{}%", ((share * 100.0).round() as i64).clamp(1, 99)),
        Reading::Begun(_) => "Begun".into(),
        Reading::Done => "Finished".into(),
    }
}

fn button(id: &str, label: &str, icon: &str, action: Value) -> Value {
    json!({"id": id, "label": label, "icon": icon, "action": action})
}

fn command(name: &str, item: &str) -> Value {
    json!({"type": "command", "op": format!("{MODULE}:{name}"), "item": item})
}

/// The button that opens the reader, by how far the person is.
fn read_button(s: &Seen<'_>) -> Value {
    let label = match s.reading {
        Reading::Not => "Read",
        Reading::Begun(_) => "Continue reading",
        Reading::Done => "Read again",
    };
    button("read", label, this::ICON, json!({"type": "navigate", "to": read_route(s.book)}))
}

/// The buttons that say a book is finished, or not read.
fn state_buttons(s: &Seen<'_>) -> Vec<Value> {
    let mut out = vec![];
    if !s.done() {
        out.push(button("finish", "Mark as finished", "check", command("finish", &s.book.id)));
    }
    if s.reading != Reading::Not {
        out.push(button("unread", "Mark as not read", "history", command("unread", &s.book.id)));
    }
    out
}

/// A book as a card: its cover, title, and a line of who wrote it.
fn card(s: &Seen<'_>, line: &str) -> Row {
    let b = s.book;
    let mut r = row(&b.id, "book", &b.title);
    put(&mut r, "subtitle", line);
    if let Some(y) = b.year {
        r.insert("year".into(), json!(y));
    }
    if !b.genres.is_empty() {
        r.insert("genres".into(), json!(b.genres));
    }
    if !b.cover.is_empty() {
        r.insert("images".into(), json!({"poster": format!("/api/v2/pictures/{}", escape(&b.cover))}));
    }
    put(&mut r, "icon", this::ICON);
    match s.reading {
        Reading::Begun(share) => {
            r.insert("progress".into(), json!(share.clamp(0.01, 0.99)));
        }
        Reading::Done => {
            r.insert("watched".into(), json!(true));
        }
        Reading::Not => {}
    }
    r.insert("route".into(), json!(book_page(b)));
    let mut actions = vec![read_button(s)];
    actions.extend(state_buttons(s));
    r.insert("actions".into(), json!(actions));
    r
}

/// A group as a card: the cover of its first book that has one, and how many there are.
fn group_card(g: &Group<'_>, by: By, library: &str) -> Row {
    let mut r = row(&format!("{}:{}", by.word(), g.key), "collection", &g.name);
    let done = g.books.iter().filter(|s| s.done()).count();
    let finished = if done > 0 { format!("{done} finished") } else { String::new() };
    put(&mut r, "subtitle", &join(&[&count(g.books.len()), &finished]));
    if let Some(c) = g.books.iter().map(|s| &s.book.cover).find(|c| !c.is_empty()) {
        r.insert("images".into(), json!({"poster": format!("/api/v2/pictures/{}", escape(c))}));
    }
    put(&mut r, "icon", if by == By::Author { "user" } else { "collection" });
    r.insert("route".into(), json!(group_page(by, &g.key, &g.name, library)));
    r
}

// ---------------------------------------------------------------- sources

/// What a source answers with.
pub struct Shelf<'a> {
    /// The host, as the person.
    pub host: &'a dyn Library,
    /// Who the page is for.
    pub who: &'a Viewer,
    /// The lists kept.
    pub shelves: &'a Shelves,
    /// The module's data.
    pub state: &'a State,
}

impl Shelf<'_> {
    /// Answers a source by its name after the module's.
    pub async fn answer(&self, name: &str, r: &SourceRequest) -> Result<SourceAnswer, Fail> {
        let p = Params::of(r);
        match name {
            "books" => self.books(&p).await,
            "groups" => self.groups(&p).await,
            "book" => self.book(&p).await,
            "about" => self.about(&p).await,
            "facts" => self.facts(&p).await,
            "notes" => self.notes(&p).await,
            _ => Ok(SourceAnswer::default()),
        }
    }

    /// The books of a shelf: all of them, a row (being read, next, new, finished), a series, an author, a format or a genre,
    /// following the page's search, filters and order.
    async fn books(&self, p: &Params<'_>) -> Result<SourceAnswer, Fail> {
        let books = self.shelves.books(self.host, self.who, &p.get("library")).await?;
        let all = shelf::seen(&books, &self.state.db()?.places(&self.who.id)?);
        let own = |name: &str| {
            let v = p.get(name);
            if v.is_empty() { p.filter(name) } else { v }
        };
        let mut ask = Ask {
            series: own("series"),
            author: p.get("author"),
            format: own("format"),
            genre: own("genre"),
            reading: own("reading"),
            year: p.filter("year").parse().ok(),
            decade: p.filter("decade").trim_end_matches('s').parse().ok(),
            words: shelf::fold(&p.filter("search")).split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect(),
        };
        let mut usual = match (ask.series.is_empty(), ask.author.is_empty()) {
            (false, _) | (_, false) => Sort::Series,
            _ => Sort::Title,
        };
        let mut found: Vec<Seen<'_>> = match p.get("show").as_str() {
            "" | "all" => all,
            "reading" => {
                usual = Sort::Read;
                all.into_iter().filter(Seen::begun).collect()
            }
            "finished" => {
                usual = Sort::Read;
                all.into_iter().filter(Seen::done).collect()
            }
            "added" => {
                usual = Sort::Added;
                all
            }
            "next" => {
                let next = shelf::next_in_series(&all);
                return Ok(p.page(&next, |s| card(s, &join(&[&s.book.series, &this::place_words(&s.book.number, &s.book.volume)]))));
            }
            // The rest of the series a book's page is about.
            "series" => {
                let id = p.get("item");
                let Some(series) = all.iter().find(|s| s.book.id == id).map(|s| s.book.series.clone()).filter(|s| !s.is_empty()) else {
                    return Ok(SourceAnswer::default());
                };
                ask.series = series;
                usual = Sort::Series;
                all.into_iter().filter(|s| s.book.id != id).collect()
            }
            _ => return Ok(SourceAnswer::default()),
        };
        found.retain(|s| ask.takes(s));
        let by = Sort::of(&p.filter("sort")).or_else(|| Sort::of(&p.get("sort"))).unwrap_or(usual);
        let down = match p.filter("desc").as_str() {
            "1" | "true" => Some(true),
            "0" | "false" => Some(false),
            _ => None,
        };
        shelf::sort(&mut found, by, down);
        let in_series = !ask.series.is_empty() && ask.series != NONE;
        Ok(p.page(&found, |s| {
            let place = this::place_words(&s.book.number, &s.book.volume);
            let line = match p.get("show").as_str() {
                "reading" => join(&[&how_far(s.reading), &s.book.by()]),
                _ if in_series => join(&[&place, &s.book.by()]),
                _ if !ask.author.is_empty() => join(&[&s.book.series, &place]),
                _ => s.book.by(),
            };
            card(s, &line)
        }))
    }

    /// The series, authors, formats or genres of a shelf, each with how many books, opening its own page.
    async fn groups(&self, p: &Params<'_>) -> Result<SourceAnswer, Fail> {
        let Some(by) = By::of(&p.get("by")) else { return Ok(SourceAnswer::default()) };
        let library = p.get("library");
        let books = self.shelves.books(self.host, self.who, &library).await?;
        let all = shelf::seen(&books, &self.state.db()?.places(&self.who.id)?);
        let mut found = shelf::groups(&all, by);
        let words = shelf::fold(&p.filter("search"));
        found.retain(|g| words.split(' ').all(|w| shelf::fold(&g.name).contains(w)));
        // The page's order turns the names round; the books with none stay last.
        if matches!(p.filter("desc").as_str(), "1" | "true") {
            let named = found.iter().filter(|g| g.key != NONE).count();
            found[..named].reverse();
        }
        Ok(p.page(&found, |g| group_card(g, by, &library)))
    }

    /// The book a page is about, as the host has it for this person, with how far they are.
    async fn one(&self, p: &Params<'_>) -> Result<Option<(Book, Option<Place>)>, Fail> {
        let id = p.get("item");
        if id.is_empty() {
            return Ok(None);
        }
        let it = match self.host.get(&id).await {
            Ok(it) => it,
            Err(e) if e.status == 404 || e.status == 403 => return Ok(None),
            Err(e) => return Err(Fail::from_host(&e)),
        };
        let place = self.state.db()?.place(&self.who.id, &it.id)?;
        // What the host saw is on the shelf's own list, when the person has one open.
        let kept = self.shelves.find(self.who, "").and_then(|all| all.iter().find(|b| b.id == it.id).cloned());
        let mut book = book_of(&it);
        if let Some(k) = kept {
            (book.host_done, book.host_begun, book.host_at) = (k.host_done, k.host_begun, k.host_at);
        }
        Ok(Some((book, place)))
    }

    /// The top of a book's page: one card with the buttons that read it, or why it can't be read here.
    async fn book(&self, p: &Params<'_>) -> Result<SourceAnswer, Fail> {
        let Some((book, place)) = self.one(p).await? else {
            let mut r = row("missing", "view", &format!("This {} isn't here", this::NOUN.0));
            put(&mut r, "subtitle", "It was removed from the library, or this profile may not see it.");
            put(&mut r, "icon", "warning");
            let back = json!({"type": "navigate", "to": format!("/page/{MODULE}")});
            r.insert("actions".into(), json!([button("shelf", "Back to the shelf", this::ICON, back)]));
            return Ok(p.page(&[()], |()| r.clone()));
        };
        let s = Seen::of(&book, place.as_ref());
        let place = this::place_words(&book.number, &book.volume);
        let line = join(&[&book.by(), &book.series, &place, &how_far(s.reading)]);
        let mut r = card(&s, &line);
        r.remove("route");
        if book.format.is_none() {
            put(&mut r, "subtitle", &no_reader(&book));
            r.insert("badges".into(), json!(["Can't be opened"]));
            r.insert("actions".into(), json!(state_buttons(&s)));
            return Ok(p.page(&[()], |()| r.clone()));
        }
        r.insert("route".into(), json!(read_route(&book)));
        if !this::marks(self.state, &self.who.id, &book.id)?.is_empty()
            && let Some(Value::Array(actions)) = r.get_mut("actions")
        {
            actions.push(export_button(&book));
        }
        Ok(p.page(&[()], |()| r.clone()))
    }

    /// What a book is about, in as many slides as it takes: a page shows a few lines of each.
    async fn about(&self, p: &Params<'_>) -> Result<SourceAnswer, Fail> {
        let Some((book, _)) = self.one(p).await? else { return Ok(SourceAnswer::default()) };
        let parts = passages(&book.about, 270);
        let numbered: Vec<(usize, String)> = parts.into_iter().enumerate().collect();
        let many = numbered.len() > 1;
        Ok(p.page(&numbered, |(i, words)| {
            let title = if many { format!("About it, part {}", i + 1) } else { "About it".into() };
            let mut r = row(&format!("about-{i}"), "view", &title);
            put(&mut r, "overview", words);
            r
        }))
    }

    /// What is known of a book, a row for each; the series, the authors and the genres open their pages.
    async fn facts(&self, p: &Params<'_>) -> Result<SourceAnswer, Fail> {
        let Some((b, place)) = self.one(p).await? else { return Ok(SourceAnswer::default()) };
        let mut rows: Vec<Row> = vec![];
        let mut fact = |id: String, title: &str, value: &str, route: Option<String>| {
            if value.is_empty() {
                return;
            }
            let mut r = row(&id, "view", title);
            put(&mut r, "trailing", value);
            put(&mut r, "route", &route.unwrap_or_default());
            rows.push(r);
        };
        for (i, a) in b.authors.iter().enumerate() {
            fact(format!("author-{i}"), this::AUTHOR, a, Some(group_page(By::Author, a, a, "")));
        }
        let number = this::place_words(&b.number, &b.volume);
        fact("series".into(), "Series", &join(&[&b.series, &number]), Some(group_page(By::Series, &b.series, &b.series, "")));
        for (i, g) in b.genres.iter().enumerate() {
            fact(format!("genre-{i}"), "Genre", g, Some(group_page(By::Genre, g, g, "")));
        }
        fact("year".into(), "Year", &b.year.map(|y| y.to_string()).unwrap_or_default(), None);
        fact("language".into(), "Language", &b.language, None);
        let length = if b.length > 0 {
            format!("{} {}", b.length, if b.length == 1 { this::LENGTH.1 } else { this::LENGTH.2 })
        } else {
            String::new()
        };
        fact("length".into(), "Length", &length, None);
        let format = b.format.map_or_else(|| b.ending.trim_start_matches('.').to_uppercase(), |f| this::format_name(f).to_owned());
        fact("format".into(), "Format", &format, b.format.map(|f| group_page(By::Format, f, this::format_name(f), "")));
        fact("size".into(), "File size", &size_words(b.size), None);
        fact("read".into(), "Read", &how_far(Seen::of(&b, place.as_ref()).reading), None);
        Ok(p.page(&rows, Clone::clone))
    }

    /// The person's notes in a book, each with a way to remove it, and one row that saves them all.
    async fn notes(&self, p: &Params<'_>) -> Result<SourceAnswer, Fail> {
        let Some((book, _)) = self.one(p).await? else { return Ok(SourceAnswer::default()) };
        let marks = this::marks(self.state, &self.who.id, &book.id)?;
        let mut rows: Vec<Row> = marks
            .iter()
            .map(|m| {
                let what = match m.kind.as_str() {
                    "bookmark" => "Bookmark",
                    "ink" => "Handwriting",
                    _ => "Highlight",
                };
                let title = if m.quote.is_empty() || m.kind != "highlight" { what } else { m.quote.as_str() };
                let mut r = row(&format!("note-{}", m.id), "view", title);
                put(&mut r, "subtitle", &join(&[&m.note, &this::chapter_words(m.chapter)]));
                put(&mut r, "icon", if m.kind == "bookmark" { this::ICON } else { "list" });
                let mut remove = command("note.remove", &book.id);
                remove["params"] = json!({"note": m.id.to_string()});
                remove["confirm"] = json!("Remove this note? It can't be brought back.");
                r.insert("actions".into(), json!([button("remove", "Remove", "close", remove)]));
                r
            })
            .collect();
        if !rows.is_empty() {
            let mut r = row("export", "view", "Save your notes");
            put(&mut r, "subtitle", "Your highlights, notes and bookmarks as a Markdown file.");
            put(&mut r, "icon", "download");
            r.insert("action".into(), export_button(&book)["action"].clone());
            rows.insert(0, r);
        }
        Ok(p.page(&rows, Clone::clone))
    }
}

/// The button that saves the notes of a book.
fn export_button(b: &Book) -> Value {
    let url = format!("/api/v2/modules/{MODULE}/reader/{}/notes.md", escape(&b.id));
    button(
        "export",
        "Save your notes",
        "download",
        json!({"type": "download", "url": url, "params": {"filename": crate::export::file_name(&b.title)}}),
    )
}

/// Why a file has no reader here.
pub fn no_reader(b: &Book) -> String {
    match b.ending.trim_start_matches('.') {
        "" => format!("{} has no reader for this format.", this::NAME),
        e => format!("{} has no reader for {} files.", this::NAME, e.to_uppercase()),
    }
}

fn size_words(bytes: i64) -> String {
    let n = bytes as f64;
    match bytes {
        ..=0 => String::new(),
        1..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.0} KB", n / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", n / 1e6),
        _ => format!("{:.1} GB", n / 1e9),
    }
}

/// Cuts a text into passages of at most `most` characters, at the end of a sentence where there is one.
pub fn passages(text: &str, most: usize) -> Vec<String> {
    let (mut out, mut now) = (vec![], String::new());
    let long = |s: &str| s.chars().count();
    // Sentences first; one longer than a passage is cut between its words.
    for sentence in text.split_inclusive(['.', '!', '?', '\n']) {
        if !now.is_empty() && long(&now) + long(sentence) > most {
            out.push(std::mem::take(&mut now));
        }
        for w in sentence.split_whitespace() {
            if !now.is_empty() && long(&now) + 1 + long(w) > most {
                out.push(std::mem::take(&mut now));
            }
            // A mark that ends a sentence stands right after its word, and "3.5" stays whole.
            let glued = sentence.starts_with(|c: char| !c.is_whitespace()) && sentence.trim_start().starts_with(w);
            if !now.is_empty() && !(glued && now.ends_with(['.', '!', '?'])) {
                now.push(' ');
            }
            now.push_str(w);
        }
    }
    if !now.is_empty() {
        out.push(now);
    }
    out
}

// ---------------------------------------------------------------- commands

impl Shelf<'_> {
    /// Runs a command by its name after the module's.
    pub async fn run(&self, name: &str, r: &CommandRequest) -> Result<Answer, Fail> {
        let item = r.item.as_deref().unwrap_or_default();
        if item.is_empty() || item.len() > 200 {
            return Err(Fail::not_found());
        }
        // Only for an item the person may see, whatever a button said.
        let it = self.host.get(item).await.map_err(|p| Fail::from_host(&p))?;
        match name {
            "finish" | "unread" => {
                if !this::KINDS.contains(&it.kind.as_str()) {
                    return Err(Fail::not_found());
                }
                let done = name == "finish";
                self.set_read(&it.id, done).await?;
                Ok(Answer::refresh().with_message(if done { "Marked as finished" } else { "Marked as not read" }, "success"))
            }
            "note.remove" => {
                let note = word(r.params.get("note")).parse().map_err(|_| Fail::not_found())?;
                this::remove_mark(self.state, &self.who.id, &it.id, note)?;
                Ok(Answer::refresh().with_message("Note removed", "success"))
            }
            _ => Err(Fail::not_found()),
        }
    }

    /// Keeps that the person finished a book, or hasn't read it, here and in the host's own history.
    async fn set_read(&self, item: &str, done: bool) -> Result<(), Fail> {
        let db = self.state.db()?;
        let total = db.place(&self.who.id, item)?.map_or(0.0, |p| p.total);
        // The place stays with a finished book; one that isn't read has none.
        let p = if done { Place { position: total, total, done, at: 0 } } else { Place::default() };
        db.put_place(&self.who.id, item, &p)?;
        self.shelves.clear();
        // A host that keeps no history, or doesn't share it, loses nothing: the shelf has its own.
        if let Err(p) = self.host.mark(item, &self.who.id, done).await {
            tracing::debug!(cat = "library", status = p.status, "the host's history wasn't changed");
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- the module's

/// Registers the sources and the commands on the module.
pub fn register(module: witty::Module, app: &Arc<App>) -> witty::Module {
    let mut m = module;
    for name in SOURCES {
        let app = app.clone();
        m = m.source(&format!("{MODULE}.{name}"), move |cx: Cx, r: SourceRequest| {
            let app = app.clone();
            async move {
                let Some(who) = viewer(&cx) else { return Ok(SourceAnswer::default()) };
                let shelf = Shelf { host: cx.host(), who: &who, shelves: &app.shelves, state: &app.state };
                shelf.answer(name, &r).await.map_err(Problem::from)
            }
        });
    }
    for name in COMMANDS {
        let app = app.clone();
        m = m.command(name, move |cx: Cx, r: CommandRequest| {
            let app = app.clone();
            async move {
                let Some(who) = viewer(&cx) else { return Err(Problem::from(Fail::not_found())) };
                let shelf = Shelf { host: cx.host(), who: &who, shelves: &app.shelves, state: &app.state };
                shelf.run(name, &r).await.map_err(Problem::from)
            }
        });
    }
    m
}

/// The filter a page sends, for a source's request.
#[cfg(test)]
pub fn filter(pairs: &[(&str, &str)]) -> Value {
    Value::Object(pairs.iter().map(|(k, v)| ((*k).to_owned(), json!(v))).collect())
}
