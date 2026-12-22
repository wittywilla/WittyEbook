// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the module asks of the server, and how. A book's bytes are read a part at a time with
//! ranged reads; what a person may open is always asked of the server as that person.

use crate::model::Fail;
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::mpsc;
use witty::{
    host::{GetItemParams, HostClient, PersonSettings, ReadItemFileParams, ReadScanFileParams},
    web::{HeaderMap, header},
};
use witty_ebook::{MAX_READ, Source};

/// One file of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRef {
    /// Its number among the item's files.
    pub index: i64,
    /// Its name.
    pub name: String,
    /// Its path in the library.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
}

/// What the module needs to know about a book.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemInfo {
    /// The item's id.
    pub id: String,
    /// Its library's id.
    pub library: String,
    /// Its kind.
    pub kind: String,
    /// Its title.
    pub title: String,
    /// Its files.
    pub files: Vec<FileRef>,
    /// It has a poster already (an administrator's, or one made earlier).
    pub has_poster: bool,
    /// When it last changed, as the server says.
    pub updated: String,
}

/// Which file to read, and how to ask for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileId {
    /// The item.
    pub item: String,
    /// The file's number.
    pub index: i64,
    /// A scan's own way in: the library and path the scan named, which the server lets the module
    /// read for ten minutes. Asked first, and the item's file when it isn't there any more.
    pub scan: Option<(String, String)>,
}

/// What putting a poster came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Put {
    /// It is the item's poster now.
    Done,
    /// The item has a picture an administrator chose: left alone.
    Kept,
    /// The server doesn't let the module change this item.
    Refused,
}

/// The server.
pub trait Hosting: Clone + Send + Sync + 'static {
    /// An item, as the module sees it.
    fn item(&self, id: &str) -> impl Future<Output = Result<ItemInfo, Fail>> + Send;

    /// Whether the person who asked may open the item: nothing otherwise (404).
    fn visible(&self, id: &str) -> impl Future<Output = Result<(), Fail>> + Send;

    /// `len` bytes of a file from `start`, or fewer at its end.
    fn read(&self, file: &FileId, start: u64, len: u64) -> impl Future<Output = Result<Vec<u8>, Fail>> + Send;

    /// Sets an item's poster.
    fn put_poster(&self, item: &str, mime: &str, data: Vec<u8>) -> impl Future<Output = Result<Put, Fail>> + Send;

    /// The module's settings, as an administrator set them.
    fn settings(&self) -> impl Future<Output = Result<BTreeMap<String, Value>, Fail>> + Send;

    /// What the person has set for themselves, with the defaults filled in.
    fn my_settings(&self) -> impl Future<Output = Result<BTreeMap<String, Value>, Fail>> + Send;

    /// Sets settings of the person's own.
    fn set_my_settings(&self, values: BTreeMap<String, Value>) -> impl Future<Output = Result<(), Fail>> + Send;

    /// The study tools' choices WittyInk keeps for the person (the `reader.ink` feature), when it is there.
    fn ink_fetch(&self) -> impl Future<Output = Option<BTreeMap<String, Value>>> + Send;

    /// Sends WittyInk the study tools' choices. Nothing when it is not there; a refused value is its problem.
    fn ink_store(&self, values: BTreeMap<String, Value>) -> impl Future<Output = Result<Option<BTreeMap<String, Value>>, Fail>> + Send;
}

/// The server, over a handler's clients: the module's, and the person's when someone asked.
#[derive(Clone)]
pub struct ClientHost {
    /// The host as the module.
    pub module: HostClient,
    /// The host as the person who asked.
    pub person: HostClient,
}

/// Other modules' shared features, called as the person who asked.
pub struct Person<'a>(pub &'a HostClient);

impl witty_ink::Features for Person<'_> {
    type Error = witty::Problem;

    async fn call(&self, name: &str, call: &str, body: &Value) -> Result<Value, witty::Problem> {
        self.0.call_feature(name, call, body).await
    }

    fn absent(p: &witty::Problem) -> bool {
        p.status == 404
    }
}

impl ClientHost {
    async fn request(&self, f: &FileId, start: u64, len: u64) -> Result<witty::web::Response, witty::Problem> {
        let mut h = HeaderMap::new();
        let range = format!("bytes={start}-{}", start + len.max(1) - 1);
        h.insert(header::RANGE, range.parse().map_err(|_| witty::Problem::mismatch("a range"))?);
        if let Some((library, path)) = &f.scan {
            let q = ReadScanFileParams { library: library.clone(), path: path.clone(), range };
            match self.module.read_scan_file(&q, h.clone()).await {
                Err(p) if p.status == 404 || p.status == 403 => {}
                other => return other,
            }
        }
        self.module.read_item_file(&f.item, f.index, &ReadItemFileParams::default(), h).await
    }
}

impl Hosting for ClientHost {
    async fn item(&self, id: &str) -> Result<ItemInfo, Fail> {
        let it = self.module.get_item(id, &GetItemParams::default()).await.map_err(|p| Fail::from_host(&p))?;
        Ok(ItemInfo {
            id: it.id,
            library: it.library,
            kind: it.kind,
            title: it.title,
            files: it
                .files
                .into_iter()
                .map(|f| FileRef { index: f.index, name: f.name, path: f.path, size: f.size.max(0) as u64 })
                .collect(),
            has_poster: it.pictures.is_some_and(|p| p.poster.is_some()),
            updated: it.updated_at.map(|t| t.to_string()).unwrap_or_default(),
        })
    }

    async fn visible(&self, id: &str) -> Result<(), Fail> {
        self.person.get_item(id, &GetItemParams::default()).await.map(drop).map_err(|p| Fail::from_host(&p))
    }

    async fn read(&self, file: &FileId, start: u64, len: u64) -> Result<Vec<u8>, Fail> {
        use http_body_util::BodyExt;
        if len == 0 {
            return Ok(vec![]);
        }
        let resp = match self.request(file, start, len).await {
            Ok(r) => r,
            // Past the end, or an empty file, has no range to give.
            Err(p) if p.status == 416 => return Ok(vec![]),
            Err(p) => return Err(Fail::from_host(&p)),
        };
        // A host that answers the whole file is read up to what was asked.
        let skip = if resp.status().as_u16() == 206 { 0 } else { start };
        let (mut seen, mut out) = (0u64, Vec::with_capacity(len.min(MAX_READ as u64) as usize));
        let mut body = resp.into_body();
        while let Some(frame) = body.frame().await {
            let Ok(data) = frame.map_err(Fail::failed)?.into_data() else { continue };
            let before = seen;
            seen += data.len() as u64;
            if seen > skip {
                let from = skip.saturating_sub(before) as usize;
                let room = (len as usize).saturating_sub(out.len());
                out.extend_from_slice(&data[from..data.len().min(from + room)]);
            }
            if out.len() as u64 >= len {
                break;
            }
        }
        Ok(out)
    }

    async fn put_poster(&self, item: &str, mime: &str, data: Vec<u8>) -> Result<Put, Fail> {
        match self.module.put_item_picture(item, "poster", mime, data).await {
            Ok(_) => Ok(Put::Done),
            Err(p) if p.status == 409 => Ok(Put::Kept),
            // The server's WM4009: the module holds only libraries it made. A coming revision of the
            // Host API lets it set the pictures of the items it claims.
            Err(p) if p.status == 403 => Ok(Put::Refused),
            Err(p) => Err(Fail::from_host(&p)),
        }
    }

    async fn settings(&self) -> Result<BTreeMap<String, Value>, Fail> {
        Ok(self.module.get_settings().await.map_err(|p| Fail::from_host(&p))?.values)
    }

    async fn my_settings(&self) -> Result<BTreeMap<String, Value>, Fail> {
        Ok(self.person.get_settings().await.map_err(|p| Fail::from_host(&p))?.person)
    }

    async fn set_my_settings(&self, values: BTreeMap<String, Value>) -> Result<(), Fail> {
        self.person.put_my_settings(&PersonSettings { values }).await.map_err(|p| Fail::from_host(&p))
    }

    async fn ink_fetch(&self) -> Option<BTreeMap<String, Value>> {
        witty_ink::fetch(&Person(&self.person)).await
    }

    async fn ink_store(&self, values: BTreeMap<String, Value>) -> Result<Option<BTreeMap<String, Value>>, Fail> {
        witty_ink::store(&Person(&self.person), &values).await.map_err(|p| Fail::from_host(&p))
    }
}

/// A book's file as a [`Source`]: each read is a ranged call to the server. It is read only from a
/// thread that may wait (`spawn_blocking`), never from the runtime's own.
pub struct HostSource<H: Hosting> {
    host: H,
    file: FileId,
    size: u64,
    handle: tokio::runtime::Handle,
}

impl<H: Hosting> HostSource<H> {
    /// A source of a file `size` bytes long, to be read from the runtime the caller is on.
    pub fn new(host: H, file: FileId, size: u64) -> Self {
        Self { host, file, size, handle: tokio::runtime::Handle::current() }
    }
}

impl<H: Hosting> Source for HostSource<H> {
    fn len(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let want = buf.len().min(MAX_READ).min(usize::try_from(self.size.saturating_sub(offset)).unwrap_or(usize::MAX));
        if want == 0 {
            return Ok(0);
        }
        let (tx, rx) = mpsc::channel();
        let (host, file) = (self.host.clone(), self.file.clone());
        self.handle.spawn(async move {
            let _ = tx.send(host.read(&file, offset, want as u64).await);
        });
        match rx.recv() {
            Ok(Ok(bytes)) => {
                let n = bytes.len().min(want);
                buf[..n].copy_from_slice(&bytes[..n]);
                Ok(n)
            }
            Ok(Err(f)) => Err(std::io::Error::other(f.message)),
            Err(_) => Err(std::io::Error::other("the server stopped answering")),
        }
    }
}
