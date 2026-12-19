//! Errors. Each has a stable code; none carries book text or a path.

use std::fmt;
use std::io;

/// Why a book could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The book has copy protection, which is never touched here.
    Protected,
    /// The file has a password.
    Encrypted,
    /// The book is over a limit of this crate.
    TooBig,
    /// The bytes are not a book of the format asked for.
    NotABook,
    /// The book is damaged: a table, a record or an archive that does not add up.
    Damaged,
    /// The book uses something this crate does not read (a kind of compression).
    Unsupported,
    /// The book has no text to read.
    NoText,
    /// No such chapter in the book.
    NotFound,
    /// The source failed to read; only the kind of failure is kept.
    Io(io::ErrorKind),
}

impl Error {
    /// A stable, lower-case code for logs and answers: `protected`, `encrypted`, `too_big`,
    /// `not_a_book`, `damaged`, `unsupported`, `no_text`, `not_found`, `io`.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Protected => "protected",
            Error::Encrypted => "encrypted",
            Error::TooBig => "too_big",
            Error::NotABook => "not_a_book",
            Error::Damaged => "damaged",
            Error::Unsupported => "unsupported",
            Error::NoText => "no_text",
            Error::NotFound => "not_found",
            Error::Io(_) => "io",
        }
    }

    /// True for a book's own locks (copy protection, a password), which are the book's, not a fault.
    pub fn is_locked(&self) -> bool {
        matches!(self, Error::Protected | Error::Encrypted)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::Protected => "this book has copy protection, so it can't be opened here",
            Error::Encrypted => "this file is protected by a password, so it can't be opened here",
            Error::TooBig => "this book is too large to open",
            Error::NotABook => "this isn't a book of this kind",
            Error::Damaged => "this book is damaged",
            Error::Unsupported => "this book uses something that isn't supported",
            Error::NoText => "this book has no readable text",
            Error::NotFound => "no such chapter in this book",
            Error::Io(_) => "the book could not be read",
        })
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e.kind())
    }
}

/// The result of this crate.
pub type Result<T> = std::result::Result<T, Error>;
