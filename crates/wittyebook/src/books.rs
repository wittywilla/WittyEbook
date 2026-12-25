// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Open books, kept for a little while: opening one reads its archive directory, or all of a
//! converted book, and a reader asks for a chapter every page turn. A few books are kept (by item,
//! size and time it changed, so a book that changed is read afresh), and at most two are being
//! counted or searched at once, so a small server isn't taken over by a long book.

use crate::formats::format_of;
use crate::host::{FileId, FileRef, HostSource, Hosting, ItemInfo};
use crate::model::Fail;
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;
use witty_ebook::{Book, Format, MAX_READ, Source};

/// How many books are kept.
const KEPT: usize = 3;

/// What kept books may weigh together, in bytes (a book that is converted weighs about twice its
/// file, an EPUB reads from the server as it goes).
const WEIGHT: usize = 32 << 20;

/// What a kept book weighs at least, in bytes.
const EPUB_WEIGHT: usize = 1 << 20;

/// What names a book that is kept: when any of it changes, it is another book.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    item: String,
    size: u64,
    updated: String,
}

struct Kept {
    key: Key,
    book: Arc<Book>,
    weight: usize,
}

/// The books that are open.
pub struct Books {
    /// What has been said of books with no cover.
    pub noted: crate::noted::Noted,
    /// Where a converted book's chapters and pictures are kept, off memory, while it is open (none: they stay in memory).
    cache: Option<std::path::PathBuf>,
    opened: std::sync::atomic::AtomicU64,
    kept: Mutex<Vec<Kept>>,
    /// One book is opened at a time: two readers asking for the same book wait for one opening.
    opening: tokio::sync::Mutex<()>,
    /// One book is converted at a time. An EPUB doesn't wait for it.
    converting: tokio::sync::Mutex<()>,
    /// The program converting is done by. None: it is done here (tests).
    worker: Option<std::path::PathBuf>,
    work: Semaphore,
}

impl Default for Books {
    fn default() -> Self {
        Self::new(None)
    }
}

/// Copies a book's file beside its converted parts, for the worker, and hands the source back.
fn copy<S: Source>(source: S, most: u64, dir: &std::path::Path, to: &std::path::Path) -> witty_ebook::Result<S> {
    if source.len() > most {
        return Err(witty_ebook::Error::TooBig);
    }
    std::fs::create_dir_all(dir)?;
    let mut out = std::fs::File::create(to)?;
    let (mut at, mut buf) = (0, vec![0; MAX_READ]);
    while at < source.len() {
        let n = source.read_at(at, &mut buf)?;
        if n == 0 {
            return Err(witty_ebook::Error::Damaged);
        }
        std::io::Write::write_all(&mut out, &buf[..n])?;
        at += n as u64;
    }
    Ok(source)
}

/// The file of an item that is read as a book, and its format.
pub fn book_file(item: &ItemInfo) -> Option<(&FileRef, Format)> {
    item.files.iter().find_map(|f| format_of(&f.name).or_else(|| format_of(&f.path)).map(|fmt| (f, fmt)))
}

impl Books {
    /// Books that keep converted chapters in files under `cache` (emptied now: whatever is there is from a process that
    /// stopped).
    pub fn new(cache: Option<std::path::PathBuf>) -> Self {
        if let Some(c) = &cache {
            let _ = std::fs::remove_dir_all(c);
        }
        Self {
            noted: Default::default(),
            cache,
            opened: std::sync::atomic::AtomicU64::new(0),
            kept: Mutex::new(Vec::new()),
            opening: tokio::sync::Mutex::new(()),
            converting: tokio::sync::Mutex::new(()),
            worker: None,
            work: Semaphore::new(2),
        }
    }

    /// From now on books are converted in a child of `program`.
    pub fn use_worker(&mut self, program: std::path::PathBuf) {
        self.worker = Some(program);
    }

    /// Converts a book in the worker, one at a time, and opens what it wrote.
    async fn converted<H: Hosting>(
        &self,
        program: &std::path::Path,
        source: HostSource<H>,
        format: Format,
        id: &str,
    ) -> Result<Book, Fail> {
        let cache = self.cache.as_ref().ok_or_else(|| Fail::limit("there is nowhere to convert this book"))?;
        let number = self.opened.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (file, folder) = (cache.join(format!("b{number}.in")), cache.join(format!("b{number}")));
        let (to, dir) = (file.clone(), cache.clone());
        let source = tokio::task::spawn_blocking(move || copy(source, format.max_input(), &dir, &to))
            .await
            .map_err(Fail::failed)?
            .map_err(|e| Fail::of_book(&e))?;
        let done = crate::worker::convert(program, id, &file, &folder).await;
        let _ = std::fs::remove_file(&file);
        if let Err(e) = done {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(e);
        }
        Book::from_converted(source, &folder).map_err(|e| Fail::of_book(&e))
    }

    fn find(&self, key: &Key) -> Option<Arc<Book>> {
        let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let at = kept.iter().position(|k| &k.key == key)?;
        // The one used last goes to the back.
        let k = kept.remove(at);
        let book = k.book.clone();
        kept.push(k);
        Some(book)
    }

    fn keep(&self, key: Key, book: Arc<Book>, weight: usize) {
        let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.retain(|k| k.key.item != key.item);
        kept.push(Kept { key, book, weight });
        // The newest stays; the oldest go while there are too many, or too heavy.
        while kept.len() > 1 && (kept.len() > KEPT || kept.iter().map(|k| k.weight).sum::<usize>() > WEIGHT) {
            kept.remove(0);
        }
    }

    /// How many books are kept.
    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len()
    }

    /// The open book of an item, opened if it isn't.
    pub async fn get<H: Hosting>(&self, host: &H, item: &ItemInfo) -> Result<Arc<Book>, Fail> {
        let (file, format) = book_file(item).ok_or_else(Fail::not_a_book)?;
        let key = Key { item: item.id.clone(), size: file.size, updated: item.updated.clone() };
        if let Some(b) = self.find(&key) {
            return Ok(b);
        }
        let program = self.worker.as_deref().filter(|_| format.is_converted());
        let lock = if program.is_some() { &self.converting } else { &self.opening };
        let Ok(_one) = tokio::time::timeout(crate::worker::TIMEOUT, lock.lock()).await else {
            return Err(Fail::limit("another book is being read: try again in a moment"));
        };
        if let Some(b) = self.find(&key) {
            return Ok(b);
        }
        let source = HostSource::new(host.clone(), FileId { item: item.id.clone(), index: file.index, scan: None }, file.size);
        if let Some(program) = program {
            let id = crate::formats::id_of(&file.name).or_else(|| crate::formats::id_of(&file.path)).ok_or_else(Fail::not_a_book)?;
            let book = Arc::new(self.converted(program, source, format, id).await?);
            self.keep(key, book.clone(), EPUB_WEIGHT);
            return Ok(book);
        }
        // A converted book is unpacked once and its chapters and pictures then live in files, so a big one costs memory only
        // while it is converted.
        let spill = format
            .is_converted()
            .then(|| self.cache.as_ref().map(|c| c.join(format!("b{}", self.opened.fetch_add(1, std::sync::atomic::Ordering::Relaxed)))))
            .flatten();
        let spilled = spill.is_some();
        let book = tokio::task::spawn_blocking(move || {
            let mut book = Book::open(source, format)?;
            if let Some(dir) = spill {
                book.spill(&dir).map_err(|_| witty_ebook::Error::Damaged)?;
            }
            Ok(book)
        })
        .await
        .map_err(Fail::failed)?
        .map_err(|e: witty_ebook::Error| Fail::of_book(&e))?;
        let book = Arc::new(book);
        let weight = if format.is_converted() && !spilled { (file.size as usize).saturating_mul(2) } else { EPUB_WEIGHT };
        self.keep(key, book.clone(), weight);
        Ok(book)
    }

    /// Does work on a book on a thread that may wait, when one of the two places for heavy work is
    /// free.
    pub async fn work<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> Result<T, Fail> {
        let _turn = self.work.acquire().await.map_err(Fail::failed)?;
        tokio::task::spawn_blocking(f).await.map_err(Fail::failed)
    }
}
