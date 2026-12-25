// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Who is asking, and how a call is refused.

use witty::{
    Problem,
    web::{IntoResponse, Response},
};

/// Who is asking, as the server said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Who {
    /// The account's id, as the server names it.
    pub id: String,
}

/// A refusal: the status, and the words for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fail {
    /// The HTTP status.
    pub status: u16,
    /// A code for programs: the host's (`WM4016`, `WM4017`, `WM4018`) or the module's own.
    pub code: &'static str,
    /// What to tell the person.
    pub message: String,
}

impl Fail {
    /// A refusal.
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into() }
    }

    /// Nothing there, or nothing the person may see.
    pub fn not_found() -> Self {
        Self::new(404, "EBOOK404", "not found")
    }

    /// The request can't be done as it is written.
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, "EBOOK400", message)
    }

    /// WM4016: this kind of book has no such thing (a page picture of a book that is text).
    pub fn not_for_books() -> Self {
        Self::new(409, "WM4016", "Not for this kind of book")
    }

    /// WM4017: no dictionary here.
    pub fn no_dictionary() -> Self {
        Self::new(404, "WM4017", "There is no dictionary here")
    }

    /// WM4018: a limit of the reader.
    pub fn limit(message: impl Into<String>) -> Self {
        Self::new(413, "WM4018", message)
    }

    /// WM4019: the item isn't a book this reader reads.
    pub fn not_a_book() -> Self {
        Self::new(404, "WM4019", "This isn't a book this reader reads")
    }

    /// The server or the database failed. What it was is logged, not told.
    pub fn failed(what: impl std::fmt::Display) -> Self {
        tracing::warn!(cat = "library", "something asked of WittyEbook failed: {what}");
        Self::new(500, "EBOOK500", "WittyEbook couldn't do that just now")
    }

    /// What the host said about a call it refused or failed: nothing found, or not for this person, is
    /// nothing found.
    pub fn from_host(p: &Problem) -> Self {
        if p.status == 404 || p.status == 403 { Self::not_found() } else { Self::failed(p) }
    }

    /// Why a book couldn't be read, in words for the person: what is wrong with the book is said, and
    /// anything about the server stays in the log.
    pub fn of_book(e: &witty_ebook::Error) -> Self {
        use witty_ebook::Error as E;
        match e {
            E::NotFound => Self::not_found(),
            E::Protected | E::Encrypted | E::TooBig | E::NoText => Self::new(422, "locked", e.to_string()),
            E::Io(_) => Self::failed(e),
            _ => Self::new(422, "unreadable", "this book could not be read"),
        }
    }
}

impl From<Fail> for Problem {
    fn from(f: Fail) -> Self {
        Problem::new(f.status, f.code, &f.message, "")
    }
}

impl From<crate::store::Error> for Fail {
    fn from(e: crate::store::Error) -> Self {
        match e {
            crate::store::Error::NotFound => Self::not_found(),
            e => Self::failed(e),
        }
    }
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        // A problem in the host's own shape, with `error` too: what the apps read from a module's routes.
        let body = serde_json::json!({
            "title": self.message,
            "status": self.status,
            "detail": self.message,
            "code": self.code,
            "error": self.message,
        });
        let status = witty::web::StatusCode::from_u16(self.status).unwrap_or(witty::web::StatusCode::INTERNAL_SERVER_ERROR);
        let headers = [(witty::web::header::CONTENT_TYPE, "application/problem+json"), (witty::web::header::CACHE_CONTROL, "no-store")];
        (status, headers, body.to_string()).into_response()
    }
}
