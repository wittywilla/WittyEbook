// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The bookshelf: whose books and places are shown to whom, what is given when nobody asks or
//! reading is off, the orders and groups, and the commands.

use crate::places::Place;
use crate::shelf::{self, By, NONE, Reading, Seen, Sort};
use crate::sources::{Fut, Library, Row, Shelf, Shelves, Viewer, filter, passages};
use crate::state::State;
use crate::this::{self, MODULE};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use witty::Problem;
use witty::host::{Item, ItemPage, ListItemsParams};
use witty::module::{CommandRequest, SourceRequest};

/// A file name the module reads.
fn file(n: &str) -> String {
    format!("{n}.{}", if MODULE == "wittyebook" { "epub" } else { "cbz" })
}

fn item(id: &str, title: &str, fields: Value) -> Item {
    let fields: serde_json::Map<String, Value> =
        fields.as_object().unwrap().iter().map(|(k, v)| (format!("{MODULE}.{k}"), v.clone())).collect();
    serde_json::from_value(json!({
        "id": id, "library": "1", "kind": this::KINDS[0], "title": title,
        "files": [{"index": 0, "name": file(id), "path": file(id), "size": 2048}],
        "fields": fields,
    }))
    .unwrap()
}

/// A host whose people each see their own items.
#[derive(Default)]
struct Host {
    items: Vec<Item>,
    /// This one says no to everything of history.
    no_history: bool,
    asked: Mutex<Vec<ListItemsParams>>,
    marked: Mutex<Vec<(String, String, bool)>>,
}

fn refused(status: u16) -> Problem {
    Problem::new(status, "WM2003", "no", "")
}

impl Library for Host {
    fn list<'a>(&'a self, q: &'a ListItemsParams) -> Fut<'a, Result<ItemPage, Problem>> {
        Box::pin(async move {
            self.asked.lock().unwrap().push(q.clone());
            if self.no_history && q.watched_by.is_some() {
                return Err(refused(403));
            }
            Ok(serde_json::from_value(json!({"items": self.items})).unwrap())
        })
    }

    fn get<'a>(&'a self, id: &'a str) -> Fut<'a, Result<Item, Problem>> {
        Box::pin(async move { self.items.iter().find(|i| i.id == id).cloned().ok_or_else(|| refused(404)) })
    }

    fn mark<'a>(&'a self, item: &'a str, person: &'a str, done: bool) -> Fut<'a, Result<(), Problem>> {
        Box::pin(async move {
            self.marked.lock().unwrap().push((item.into(), person.into(), done));
            if self.no_history { Err(refused(403)) } else { Ok(()) }
        })
    }
}

fn three() -> Host {
    Host {
        items: vec![
            item("a10", "Part 10", json!({"series": "Tales", "number": "10", this::AUTHOR_FIELD: "Ann Lee"})),
            item("a2", "Part 2", json!({"series": "Tales", "number": "2", this::AUTHOR_FIELD: "Ann Lee"})),
            item("a1", "Part 1", json!({"series": "Tales", "number": "1", this::AUTHOR_FIELD: "Ann Lee"})),
            item("b", "Another", json!({})),
        ],
        ..Default::default()
    }
}

struct World {
    _dir: tempfile::TempDir,
    state: State,
    shelves: Shelves,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    World { state: State::new(Some(dir.path().to_path_buf())), _dir: dir, shelves: Shelves::default() }
}

fn person(id: &str) -> Viewer {
    Viewer { id: id.into(), limited: false }
}

impl World {
    async fn ask(&self, host: &Host, who: &str, name: &str, params: Value) -> Vec<Row> {
        let who = person(who);
        let shelf = Shelf { host, who: &who, shelves: &self.shelves, state: &self.state };
        let params: BTreeMap<String, Value> = serde_json::from_value(params).unwrap();
        shelf.answer(name, &SourceRequest { params, ..Default::default() }).await.unwrap().items
    }

    async fn run(&self, host: &Host, who: &str, name: &str, item: &str, params: Value) -> Result<witty::Answer, crate::model::Fail> {
        let who = person(who);
        let shelf = Shelf { host, who: &who, shelves: &self.shelves, state: &self.state };
        let params = serde_json::from_value(params).unwrap();
        shelf.run(name, &CommandRequest { screen: MODULE.into(), section: None, item: Some(item.into()), params }).await
    }
}

fn titles(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r["title"].as_str().unwrap()).collect()
}

#[tokio::test(flavor = "current_thread")]
async fn a_shelf_is_asked_for_as_the_person_and_only_shows_what_the_host_gave() {
    let (w, host) = (world(), three());
    let rows = w.ask(&host, "1", "books", json!({})).await;
    assert_eq!(titles(&rows), ["Another", "Part 1", "Part 2", "Part 10"], "numbers in titles are numbers");
    assert_eq!(host.asked.lock().unwrap()[0].watched_by.as_deref(), Some("1"));
    // Another person's list is asked for again, never taken from the first one's.
    let nothing = Host::default();
    assert!(w.ask(&nothing, "2", "books", json!({})).await.is_empty());
    assert!(w.ask(&nothing, "2", "groups", json!({"by": "series"})).await.is_empty());
    // A book they may not see says it isn't here, and has no notes, facts or description.
    let gone = w.ask(&nothing, "2", "book", json!({"item": "a1"})).await;
    assert_eq!((gone.len(), gone[0]["id"].as_str()), (1, Some("missing")));
    for source in ["about", "facts", "notes"] {
        assert!(w.ask(&nothing, "2", source, json!({"item": "a1"})).await.is_empty(), "{source}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn places_are_each_persons_own() {
    let (w, host) = (world(), three());
    let db = w.state.db().unwrap();
    db.put_place("1", "a1", &Place { position: 5.0, total: 10.0, ..Default::default() }).unwrap();
    db.put_place("1", "b", &Place { position: 3.0, total: 3.0, done: true, at: 0 }).unwrap();
    let mine = w.ask(&host, "1", "books", json!({"show": "reading"})).await;
    assert_eq!((titles(&mine), mine[0]["progress"].as_f64()), (vec!["Part 1"], Some(0.5)));
    assert_eq!(titles(&w.ask(&host, "1", "books", json!({"show": "finished"})).await), ["Another"]);
    assert!(w.ask(&host, "2", "books", json!({"show": "reading"})).await.is_empty());
    assert!(w.ask(&host, "2", "books", json!({"show": "finished"})).await.is_empty());
    // An account that goes takes its places, and nobody else's.
    db.put_place("2", "a1", &Place { position: 1.0, total: 10.0, ..Default::default() }).unwrap();
    w.state.heard(witty::events::USER_DELETED, &json!({"user": "1"})).unwrap();
    assert!(db.places("1").unwrap().is_empty());
    assert_eq!(db.places("2").unwrap().len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn commands_change_only_the_persons_own_and_only_what_they_may_see() {
    let (w, host) = (world(), three());
    w.run(&host, "1", "finish", "a1", json!({})).await.unwrap();
    assert_eq!(*host.marked.lock().unwrap(), [("a1".to_owned(), "1".to_owned(), true)]);
    let db = w.state.db().unwrap();
    assert!(db.place("1", "a1").unwrap().unwrap().done);
    assert_eq!(db.place("2", "a1").unwrap(), None);
    assert_eq!(w.run(&host, "1", "finish", "hidden", json!({})).await.unwrap_err().status, 404);
    assert_eq!(db.place("1", "hidden").unwrap(), None, "nothing is kept of a book they may not see");
    // The next of the series follows, and marking it as not read takes it back.
    assert_eq!(titles(&w.ask(&host, "1", "books", json!({"show": "next"})).await), ["Part 2"]);
    w.run(&host, "1", "unread", "a1", json!({})).await.unwrap();
    assert!(w.ask(&host, "1", "books", json!({"show": "next"})).await.is_empty());
    // A note is removed by its owner alone.
    assert_eq!(w.run(&host, "1", "note.remove", "a1", json!({"note": "1"})).await.unwrap_err().status, 404);
    assert_eq!(w.run(&host, "1", "note.remove", "a1", json!({"note": "x"})).await.unwrap_err().status, 404);
}

#[tokio::test(flavor = "current_thread")]
async fn a_host_that_shares_no_history_still_has_a_shelf() {
    let (w, host) = (world(), Host { no_history: true, ..three() });
    assert_eq!(w.ask(&host, "1", "books", json!({})).await.len(), 4);
    w.run(&host, "1", "finish", "b", json!({})).await.unwrap();
    assert_eq!(titles(&w.ask(&host, "1", "books", json!({"show": "finished"})).await), ["Another"]);
    let asked = host.asked.lock().unwrap();
    assert_eq!(asked.iter().filter(|q| q.watched_by.is_some()).count(), 1, "it is asked for only once");
}

#[tokio::test(flavor = "current_thread")]
async fn search_groups_and_an_unread_format() {
    let (w, mut host) = (world(), three());
    let found = w.ask(&host, "1", "books", json!({"filter": filter(&[("search", "LEE  part 2")])})).await;
    assert_eq!(titles(&found), ["Part 2"]);
    let series = w.ask(&host, "1", "groups", json!({"by": "series"})).await;
    assert_eq!(titles(&series), ["Tales", "Not in a series"]);
    let of = w.ask(&host, "1", "books", json!({"series": "Tales"})).await;
    assert_eq!(titles(&of), ["Part 1", "Part 2", "Part 10"]);
    assert_eq!(titles(&w.ask(&host, "1", "books", json!({"series": NONE})).await), ["Another"]);
    // A file of another format has a card that says so, and no button that reads it.
    host.items[3].files[0].name = "b.xyz".into();
    host.items[3].files[0].path = "b.xyz".into();
    let card = w.ask(&host, "1", "book", json!({"item": "b"})).await;
    assert!(card[0]["subtitle"].as_str().unwrap().ends_with("has no reader for XYZ files."));
    assert!(card[0]["actions"].as_array().unwrap().iter().all(|a| a["id"] != "read"));
}

#[test]
fn what_the_reader_kept_and_what_the_host_saw() {
    let it = |done: bool, at: &str| -> Item {
        let mut v = serde_json::to_value(item("a", "A", json!({}))).unwrap();
        v["watched"] = json!([{"person": "1", "done": done, "position": 2.0, "at": at}]);
        serde_json::from_value(v).unwrap()
    };
    let done = crate::sources::book_of(&it(true, "2026-01-02T00:00:00Z"));
    assert_eq!(Seen::of(&done, None).reading, Reading::Done);
    let mine = |at| Place { position: 1.0, total: 4.0, done: false, at };
    assert_eq!(Seen::of(&done, Some(&mine(1))).reading, Reading::Done, "finished elsewhere since");
    assert_eq!(Seen::of(&done, Some(&mine(i64::MAX))).reading, Reading::Begun(0.25), "begun again since");
    assert!(Seen::of(&crate::sources::book_of(&it(false, "2026-01-02T00:00:00Z")), None).begun());
    assert!(!Place { position: 5.0, total: 4.0, ..Default::default() }.fits());
    assert!(!Place { position: f64::NAN, total: 4.0, ..Default::default() }.fits());
}

#[test]
fn a_place_is_an_object_that_fits() {
    let of = |v: serde_json::Value| crate::routes::place_of(v.to_string().as_bytes());
    assert_eq!(of(json!({"position": 1.5, "total": 4, "done": false})).map(|p| p.position), Some(1.5));
    for bad in
        [json!([]), json!([3, 4]), json!({"position": 5, "total": 4}), json!({"position": -1}), json!({"position": "x"}), json!(null)]
    {
        assert!(of(bad.clone()).is_none(), "{bad}");
    }
}

#[test]
fn orders_put_what_is_missing_last() {
    let books: Vec<shelf::Book> = three().items.iter().map(crate::sources::book_of).collect();
    let mut seen = shelf::seen(&books, &HashMap::new());
    let ids = |s: &[Seen<'_>]| s.iter().map(|x| x.book.id.clone()).collect::<Vec<_>>();
    shelf::sort(&mut seen, Sort::Series, None);
    assert_eq!(ids(&seen), ["a1", "a2", "a10", "b"]);
    shelf::sort(&mut seen, Sort::Series, Some(true));
    assert_eq!(ids(&seen), ["a10", "a2", "a1", "b"]);
    shelf::sort(&mut seen, Sort::Author, Some(true));
    assert_eq!(ids(&seen).last().unwrap(), "b");
    assert_eq!(shelf::groups(&seen, By::Author).last().unwrap().key, NONE);
}

#[test]
fn a_description_is_cut_at_its_sentences() {
    assert_eq!(passages("One two. Three four! Five", 12), ["One two.", "Three four!", "Five"]);
    assert_eq!(passages("Version 3.5 is out.", 100), ["Version 3.5 is out."]);
    assert_eq!(passages("", 10), Vec::<String>::new());
    assert!(passages(&"word ".repeat(300), 50).iter().all(|p| p.chars().count() <= 50));
}

/// What is exported and taken in holds only books the person may open now.
#[tokio::test(flavor = "current_thread")]
async fn export_and_import_keep_to_the_books_the_person_may_open() {
    let w = world();
    let host = three();
    let db = w.state.db().unwrap();
    let mark = |quote: &str| witty_ink::notes::Note { kind: "highlight".into(), quote: quote.into(), ..Default::default() };
    db.add_new("1", "a1", vec![mark("seen")]).unwrap();
    db.add_new("1", "gone", vec![mark("hidden")]).unwrap();
    let doc = crate::files::export_kept(&db, &host, "1").await.unwrap();
    assert!(doc["items"].get("a1").is_some() && doc["items"].get("gone").is_none(), "{doc}");

    let forged = json!({"items": {"gone": {"notes": [{"kind": "highlight", "quote": "new"}]}}});
    let said = crate::files::import_kept(&db, &host, "1", forged.to_string().as_bytes()).await.unwrap();
    assert_eq!(said["taken"], 0);
    assert_eq!(db.ink_notes("1", "gone").unwrap().len(), 1);
}
