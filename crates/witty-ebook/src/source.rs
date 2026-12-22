//! Where a book's bytes come from.

use std::io;
use std::sync::Arc;

use crate::error::{Error, Result};

/// Random access to a book's bytes. The module backs it with ranged reads, so this crate asks for
/// as little as it can: a ZIP's end and central directory, then single entries.
pub trait Source {
    /// The size in bytes.
    fn len(&self) -> u64;
    /// True when there are no bytes.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Reads at `offset` into `buf` and says how many bytes it read. May read fewer than asked
    /// (callers loop); 0 at or past the end.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;
}

impl Source for [u8] {
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let Ok(start) = usize::try_from(offset) else { return Ok(0) };
        let Some(rest) = self.get(start..) else { return Ok(0) };
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }
}

impl Source for Vec<u8> {
    fn len(&self) -> u64 {
        self.as_slice().len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.as_slice().read_at(offset, buf)
    }
}

/// A book's file on disk.
#[derive(Debug)]
pub struct FileSource {
    file: std::fs::File,
    len: u64,
}

impl FileSource {
    /// Opens a file to read it as a book. Its size is taken now.
    pub fn open(path: &std::path::Path) -> io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }
}

impl Source for FileSource {
    fn len(&self) -> u64 {
        self.len
    }
    #[cfg(unix)]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::unix::fs::FileExt::read_at(&self.file, buf, offset)
    }
    #[cfg(windows)]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::windows::fs::FileExt::seek_read(&self.file, buf, offset)
    }
}

impl<T: Source + ?Sized> Source for &T {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        (**self).read_at(offset, buf)
    }
}

impl<T: Source + ?Sized> Source for Arc<T> {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        (**self).read_at(offset, buf)
    }
}

/// Reads exactly `len` bytes at `offset`, in calls of at most [`MAX_READ`] each. A source that ends
/// early is a damaged book.
pub(crate) fn read_range(src: &dyn Source, offset: u64, len: usize) -> Result<Vec<u8>> {
    let end = offset.checked_add(len as u64).ok_or(Error::Damaged)?;
    if end > src.len() {
        return Err(Error::Damaged);
    }
    let mut out = vec![0u8; len];
    let mut done = 0usize;
    while done < len {
        let want = (len - done).min(MAX_READ);
        let n = loop {
            match src.read_at(offset + done as u64, &mut out[done..done + want]) {
                Ok(n) => break n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        };
        if n == 0 {
            return Err(Error::Damaged);
        }
        done += n;
    }
    Ok(out)
}

/// The most one `read_at` call is asked for: the host answers ranged reads of up to 4 MiB.
pub const MAX_READ: usize = 4 << 20;

/// Reads a whole source, as long as it is at most `limit` bytes.
pub(crate) fn read_all(src: &dyn Source, limit: u64) -> Result<Vec<u8>> {
    let len = src.len();
    if len > limit {
        return Err(Error::TooBig);
    }
    let len = usize::try_from(len).map_err(|_| Error::TooBig)?;
    // Grown as it is read, so a source that lies about its size costs only what it delivers.
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < len {
        let want = (len - at).min(MAX_READ);
        out.resize(at + want, 0);
        let n = src.read_at(at as u64, &mut out[at..at + want]).map_err(Error::from)?;
        if n == 0 {
            return Err(Error::Damaged);
        }
        at += n;
        out.truncate(at);
    }
    Ok(out)
}
