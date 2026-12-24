// SPDX-License-Identifier: AGPL-3.0-or-later
//
// WittyEbook - Reads books: EPUB and twelve other formats, notes, settings and definitions.
// Copyright (C) 2026 WittyWilla and contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published
// by the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program. If not, see <https://www.gnu.org/licenses/>.

//! WittyEbook, a module for WittyMediaServer (module API 7): the reader of books. It takes a book
//! apart for the host (what it has, a chapter made safe, search), says which files are books and what
//! they say about themselves, sets a book's cover as its poster, draws the pages
//! of a bookshelf, and keeps each person's notes, places and reader settings in a database of its own. It runs when something needs it and stops when idle.

mod books;
mod cover;
mod define;
mod files;
mod host;
mod model;
mod noted;
mod notes;
mod prefs;
mod reader;
mod routes;
mod scan;
#[cfg(test)]
mod shelf_tests;
mod sources;
mod state;
#[cfg(test)]
mod tests;
mod this;
mod worker;

// Reading, the data model and its storage are the core crate's; the module is what stands between it and the server.
pub(crate) use witty_ebook::{export, formats, places, shelf, store};

use model::Fail;
use routes::App;
use serde_json::Value;
use std::sync::Arc;
use witty::{
    Cx, Module, Problem, events,
    host::ListItemsParams,
    module::{BackupPrepared, Describe, Described, Event, Identified, Identify, Uninstall},
};

/// An account was deleted: what the module kept of it goes too.
async fn forget(app: Arc<App>, event: Event) -> Result<(), Problem> {
    Ok(app.state.heard(&event.r#type, &event.data)?)
}

/// A book was added or changed: its cover becomes the item's poster.
async fn item_changed(app: Arc<App>, cx: Cx, event: Event) -> Result<(), Problem> {
    app.shelves.clear();
    match scan::on_item(&app.books, &routes::host(&cx), &event.data).await {
        Ok(_) => {}
        // A book that went in the meantime has no cover to give.
        Err(f) if f.status < 500 => tracing::debug!(cat = "library", code = f.code, "no cover for a book"),
        Err(f) => return Err(f.into()),
    }
    Ok(())
}

/// One walk of a library at a time.
static WALK: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// A scan finished: each book of that library with no cover is offered one, so that none waits for its file to change.
/// The work goes on after the event is answered; what a stop leaves over is done after the next scan.
async fn scanned(app: Arc<App>, cx: Cx, event: Event) -> Result<(), Problem> {
    let Some(library) = event.data.get("library").and_then(Value::as_str).map(str::to_owned) else { return Ok(()) };
    let (client, host) = (cx.host_as_module().clone(), routes::host(&cx));
    tokio::spawn(async move {
        let Ok(_one) = WALK.acquire().await else { return };
        let mut ask = ListItemsParams { library: Some(library), limit: Some(200), ..Default::default() };
        loop {
            let Ok(page) = client.list_items(&ask).await else { return };
            for item in page.items {
                if item.pictures.as_ref().is_some_and(|p| p.poster.is_some()) {
                    continue;
                }
                match scan::cover(&app.books, &host, &item.id).await {
                    // A server that refuses one refuses them all.
                    Ok(scan::Cover::Refused) => return,
                    Ok(scan::Cover::Set) => app.shelves.clear(),
                    Ok(_) => {}
                    Err(f) => tracing::debug!(cat = "library", code = f.code, "no cover for a book"),
                }
            }
            match page.next {
                Some(next) if ask.cursor.as_ref() != Some(&next) => ask.cursor = Some(next),
                _ => return,
            }
        }
    });
    Ok(())
}

/// The module is being removed.
async fn uninstall(app: Arc<App>, u: Uninstall) -> Result<(), Problem> {
    app.state.uninstall(u.remove_data).map_err(|e| Problem::new(500, "EBOOK500", "WittyEbook couldn't remove its data", e.to_string()))
}

/// The person behind a call of the shared feature: nobody is refused, and a profile that may not read has no notes.
fn asker(cx: &Cx) -> Result<sources::Viewer, Fail> {
    routes::who_of(cx.person())?;
    sources::viewer(cx).ok_or_else(Fail::not_found)
}

fn asked<T: serde::de::DeserializeOwned>(request: Value) -> Result<T, Fail> {
    serde_json::from_value(request).map_err(|_| Fail::bad("that isn't what the call takes"))
}

fn said(answer: &impl serde::Serialize) -> Result<Value, Problem> {
    serde_json::to_value(answer).map_err(|e| Fail::failed(e).into())
}

/// The shared feature `notes.ebook`: the person's notes, for WittyInk's page of every reader's notes.
fn share(module: Module, app: &Arc<App>) -> Module {
    const NAME: &str = "notes.ebook";
    let [a, b, c] = std::array::from_fn::<Arc<App>, 3, _>(|_| app.clone());
    module
        .feature(NAME, "list", move |cx: Cx, r: Value| {
            let app = a.clone();
            async move {
                let who = asker(&cx)?;
                let db = app.state.db()?;
                said(&files::shared_list(&db, &app.shelves, cx.host(), &routes::copies(&app, &cx), &who, &asked(r)?).await?)
            }
        })
        .feature(NAME, "remove", move |cx: Cx, r: Value| {
            let app = b.clone();
            async move {
                let who = asker(&cx)?;
                let db = app.state.db()?;
                files::shared_remove(&db, cx.host(), &who, &asked(r)?).await?;
                Ok::<Value, Problem>(serde_json::json!({}))
            }
        })
        .feature(NAME, "add", move |cx: Cx, r: Value| {
            let app = c.clone();
            async move {
                let who = asker(&cx)?;
                let db = app.state.db()?;
                let ask = asked(r)?;
                said(&files::shared_add(&db, &app.shelves, cx.host(), &routes::copies(&app, &cx), &who, ask).await?)
            }
        })
}

// One thread is enough for work that is mostly waiting, and it keeps the module small.
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == worker::ARG) {
        return worker::run(&args);
    }
    let mut app = App::new(state::State::new(witty::data()));
    // A program that can't name itself converts nothing: it is never done in this process.
    app.books.use_worker(std::env::current_exe().unwrap_or_default());
    let app = Arc::new(app);
    // Each handler holds the app, and hands a copy to every call.
    let [a, b, c, d, e, f, g, h] = std::array::from_fn::<Arc<App>, 8, _>(|_| app.clone());
    share(sources::register(Module::new(), &app), &app)
        .routes(routes::router(app.clone()))
        .identify(|_, r: Identify| async move { Ok::<Identified, Problem>(scan::identify(&r)) })
        .describe(move |cx, r: Describe| {
            let app = a.clone();
            async move { Ok::<Described, Problem>(scan::describe(&app.books, &routes::host(&cx), &r).await?) }
        })
        .event(events::USER_DELETED, move |_, ev| forget(b.clone(), ev))
        .event(events::LIBRARY_ITEM_ADDED, {
            let app = app.clone();
            move |cx, ev| item_changed(app.clone(), cx, ev)
        })
        .event(events::LIBRARY_ITEM_REMOVED, {
            let app = app.clone();
            move |_, _: Event| {
                app.shelves.clear();
                async { Ok(()) }
            }
        })
        .event(events::LIBRARY_SCAN_FINISHED, move |cx, ev| scanned(h.clone(), cx, ev))
        .event(events::LIBRARY_ITEM_CHANGED, move |cx, ev| item_changed(c.clone(), cx, ev))
        .backup(move |_| {
            let app = d.clone();
            async move { Ok(app.state.flush().map(|()| BackupPrepared::default())?) }
        })
        .quiesce(move |_| {
            let app = e.clone();
            async move { Ok(app.state.quiesce()?) }
        })
        .restore(move |_| {
            let app = f.clone();
            async move {
                app.state.restore();
                Ok(())
            }
        })
        .uninstall(move |_, u| uninstall(g.clone(), u))
        .run()
        .await
}
