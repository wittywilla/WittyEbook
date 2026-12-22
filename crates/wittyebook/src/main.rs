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
mod host;
mod model;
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

// Reading, the data model and its storage are the core crate's; the module is what stands between it and the server.
pub(crate) use witty_ebook::{export, formats, places, shelf, store};

use routes::App;
use std::sync::Arc;
use witty::{
    Cx, Module, Problem, events,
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
        Ok(scan::Cover::Refused) => tracing::debug!(cat = "library", "the server doesn't let the module set a book's picture yet"),
        Ok(_) => {}
        // A book that can't be read has no cover; the reader says why when someone opens it.
        Err(f) if f.status < 500 => tracing::debug!(cat = "library", code = f.code, "no cover for a book"),
        Err(f) => return Err(f.into()),
    }
    Ok(())
}

/// The module is being removed.
async fn uninstall(app: Arc<App>, u: Uninstall) -> Result<(), Problem> {
    app.state.uninstall(u.remove_data).map_err(|e| Problem::new(500, "EBOOK500", "WittyEbook couldn't remove its data", e.to_string()))
}

// One thread is enough for work that is mostly waiting, and it keeps the module small.
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let app = Arc::new(App::new(state::State::new(witty::data())));
    // Each handler holds the app, and hands a copy to every call.
    let [a, b, c, d, e, f, g] = std::array::from_fn::<Arc<App>, 7, _>(|_| app.clone());
    sources::register(Module::new(), &app)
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
