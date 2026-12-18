//! A ZIP reader over random access: the central directory once, then one entry at a time. Every
//! number in the file is checked against the source's real size, and every inflate has an output
//! limit, so a hostile archive costs what its limits say and no more.

use std::collections::HashMap;

use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_with_limit};

use crate::error::{Error, Result};
use crate::limits::{MAX_ENTRY, MAX_ZIP_DIRECTORY, MAX_ZIP_ENTRIES, MAX_ZIP_NAME};
use crate::source::{Source, read_range};

const EOCD_SIG: u32 = 0x0605_4b50;
const EOCD64_SIG: u32 = 0x0606_4b50;
const LOCATOR64_SIG: u32 = 0x0706_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const LOCAL_SIG: u32 = 0x0403_4b50;
/// The end record is at most this far from the end: its fixed part and the longest comment.
const EOCD_SEARCH: usize = 22 + 65535;
/// The first, small read of the end of the file, which holds the record when there is no comment.
const EOCD_FIRST: usize = 1024;
/// What is read beyond a local header's fixed part and name, to cover its extra field.
const LOCAL_EXTRA_GUESS: usize = 512;
/// Entries compressed to this size or less come in the same read as their local header.
const INLINE_ENTRY: u64 = 256 << 10;

/// One file in the archive, from its central directory record.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub name: String,
    pub flags: u16,
    pub method: u16,
    pub csize: u64,
    pub size: u64,
    pub offset: u64,
}

impl Entry {
    /// True when the entry has a password.
    pub fn encrypted(&self) -> bool {
        self.flags & 1 != 0
    }
}

/// The entries of an archive.
#[derive(Debug)]
pub(crate) struct Zip {
    pub entries: Vec<Entry>,
    by_name: HashMap<String, usize>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

impl Zip {
    /// Reads the central directory. `max_entries` is the most the caller accepts.
    pub fn open(src: &dyn Source, max_entries: usize) -> Result<Zip> {
        let len = src.len();
        if len < 22 {
            return Err(Error::NotABook);
        }
        let (tail, tail_at) = {
            let first = EOCD_FIRST.min(len as usize);
            let t = read_range(src, len - first as u64, first)?;
            match find_eocd(&t) {
                Some(_) => (t, len - first as u64),
                None if (len as usize) > first => {
                    let n = EOCD_SEARCH.min(len as usize);
                    (read_range(src, len - n as u64, n)?, len - n as u64)
                }
                None => return Err(Error::NotABook),
            }
        };
        let pos = find_eocd(&tail).ok_or(Error::NotABook)?;
        let mut total = u64::from(u16_at(&tail, pos + 10).ok_or(Error::NotABook)?);
        let mut cd_size = u64::from(u32_at(&tail, pos + 12).ok_or(Error::NotABook)?);
        let mut cd_off = u64::from(u32_at(&tail, pos + 16).ok_or(Error::NotABook)?);
        // ZIP64: the locator sits just before the end record.
        if pos >= 20 && u32_at(&tail, pos - 20) == Some(LOCATOR64_SIG) {
            let at = u64_at(&tail, pos - 20 + 8).ok_or(Error::Damaged)?;
            if at.checked_add(56).is_none_or(|e| e > len) {
                return Err(Error::Damaged);
            }
            let rec = read_range(src, at, 56)?;
            if u32_at(&rec, 0) != Some(EOCD64_SIG) {
                return Err(Error::Damaged);
            }
            total = u64_at(&rec, 32).ok_or(Error::Damaged)?;
            cd_size = u64_at(&rec, 40).ok_or(Error::Damaged)?;
            cd_off = u64_at(&rec, 48).ok_or(Error::Damaged)?;
        }
        let _ = tail_at;
        if total > MAX_ZIP_ENTRIES as u64 || total > max_entries as u64 || cd_size > MAX_ZIP_DIRECTORY {
            return Err(Error::TooBig);
        }
        if cd_off.checked_add(cd_size).is_none_or(|e| e > len) {
            return Err(Error::Damaged);
        }
        let cd = read_range(src, cd_off, cd_size as usize)?;
        let mut entries: Vec<Entry> = Vec::with_capacity((total as usize).min(4096));
        let mut p = 0usize;
        while p + 46 <= cd.len() && u32_at(&cd, p) == Some(CENTRAL_SIG) {
            if entries.len() >= MAX_ZIP_ENTRIES || entries.len() >= max_entries {
                return Err(Error::TooBig);
            }
            let flags = u16_at(&cd, p + 8).ok_or(Error::Damaged)?;
            let method = u16_at(&cd, p + 10).ok_or(Error::Damaged)?;
            let mut csize = u64::from(u32_at(&cd, p + 20).ok_or(Error::Damaged)?);
            let mut size = u64::from(u32_at(&cd, p + 24).ok_or(Error::Damaged)?);
            let nlen = usize::from(u16_at(&cd, p + 28).ok_or(Error::Damaged)?);
            let elen = usize::from(u16_at(&cd, p + 30).ok_or(Error::Damaged)?);
            let clen = usize::from(u16_at(&cd, p + 32).ok_or(Error::Damaged)?);
            let mut offset = u64::from(u32_at(&cd, p + 42).ok_or(Error::Damaged)?);
            if nlen > MAX_ZIP_NAME {
                return Err(Error::TooBig);
            }
            let name_end = p + 46 + nlen;
            let extra_end = name_end + elen;
            let next = extra_end + clen;
            if next > cd.len() {
                break;
            }
            let name = String::from_utf8_lossy(&cd[p + 46..name_end]).into_owned();
            if size == 0xFFFF_FFFF || csize == 0xFFFF_FFFF || offset == 0xFFFF_FFFF {
                let mut x = name_end;
                while x + 4 <= extra_end {
                    let id = u16_at(&cd, x).unwrap_or(0);
                    let sz = usize::from(u16_at(&cd, x + 2).unwrap_or(0));
                    let body = x + 4;
                    if body + sz > extra_end {
                        break;
                    }
                    if id == 1 {
                        let mut q = body;
                        let mut next_u64 = |q: &mut usize| {
                            let v = u64_at(&cd, *q).filter(|_| *q + 8 <= body + sz);
                            *q += 8;
                            v
                        };
                        if size == 0xFFFF_FFFF {
                            size = next_u64(&mut q).ok_or(Error::Damaged)?;
                        }
                        if csize == 0xFFFF_FFFF {
                            csize = next_u64(&mut q).ok_or(Error::Damaged)?;
                        }
                        if offset == 0xFFFF_FFFF {
                            offset = next_u64(&mut q).ok_or(Error::Damaged)?;
                        }
                    }
                    x = body + sz;
                }
            }
            entries.push(Entry { name, flags, method, csize, size, offset });
            p = next;
        }
        let mut by_name = HashMap::with_capacity(entries.len());
        for (i, e) in entries.iter().enumerate() {
            by_name.entry(e.name.clone()).or_insert(i);
        }
        Ok(Zip { entries, by_name })
    }

    /// The entry with exactly this name.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// The entry with this name in any case: META-INF isn't always spelled the same.
    pub fn find_ci(&self, name: &str) -> Option<usize> {
        self.find(name).or_else(|| self.entries.iter().position(|e| e.name.eq_ignore_ascii_case(name)))
    }

    /// True when any entry has a password.
    pub fn any_encrypted(&self) -> bool {
        self.entries.iter().any(Entry::encrypted)
    }

    /// An entry's bytes, whole. More than `max` is [`Error::TooBig`], whatever its header says.
    pub fn read(&self, src: &dyn Source, idx: usize, max: usize) -> Result<Vec<u8>> {
        let (v, cut) = self.read_inner(src, idx, max, false)?;
        if cut { Err(Error::TooBig) } else { Ok(v) }
    }

    /// An entry's bytes, up to `max` (the rest is not read), and what could be unpacked of a
    /// damaged one.
    pub fn read_prefix(&self, src: &dyn Source, idx: usize, max: usize) -> Result<Vec<u8>> {
        Ok(self.read_inner(src, idx, max, true)?.0)
    }

    fn read_inner(&self, src: &dyn Source, idx: usize, max: usize, prefix: bool) -> Result<(Vec<u8>, bool)> {
        let e = self.entries.get(idx).ok_or(Error::NotFound)?;
        if e.encrypted() {
            return Err(Error::Encrypted);
        }
        if !prefix && e.size > max as u64 {
            return Err(Error::TooBig);
        }
        if e.method != 0 && e.method != 8 {
            return Err(Error::Unsupported);
        }
        if e.csize > MAX_ENTRY as u64 {
            return Err(Error::TooBig);
        }
        let head = 30 + e.name.len() + LOCAL_EXTRA_GUESS;
        let inline = if e.csize <= INLINE_ENTRY { e.csize as usize } else { 0 };
        let avail = src.len().saturating_sub(e.offset);
        let first = ((head + inline) as u64).min(avail) as usize;
        let buf = read_range(src, e.offset, first)?;
        if u32_at(&buf, 0) != Some(LOCAL_SIG) {
            return Err(Error::Damaged);
        }
        let nlen = usize::from(u16_at(&buf, 26).ok_or(Error::Damaged)?);
        let elen = usize::from(u16_at(&buf, 28).ok_or(Error::Damaged)?);
        let data_at = 30 + nlen + elen;
        // For a stored entry only what is wanted is read.
        let want = if e.method == 0 { e.csize.min(max as u64 + 1) } else { e.csize };
        let data: Vec<u8> = match buf.get(data_at..data_at + want as usize) {
            Some(d) => d.to_vec(),
            None => read_range(src, e.offset + data_at as u64, want as usize)?,
        };
        if e.method == 0 {
            let cut = data.len() > max;
            let mut data = data;
            data.truncate(max);
            return Ok((data, cut));
        }
        match decompress_to_vec_with_limit(&data, max.saturating_add(1)) {
            Ok(mut v) => {
                let cut = v.len() > max;
                v.truncate(max);
                Ok((v, cut))
            }
            Err(err) if err.status == TINFLStatus::HasMoreOutput => {
                let mut v = err.output;
                v.truncate(max);
                Ok((v, true))
            }
            Err(err) if prefix => Ok((err.output, false)),
            Err(_) => Err(Error::Damaged),
        }
    }
}

/// The last end record in `t` whose comment fits what follows it.
fn find_eocd(t: &[u8]) -> Option<usize> {
    if t.len() < 22 {
        return None;
    }
    let mut p = t.len() - 22;
    loop {
        if u32_at(t, p) == Some(EOCD_SIG) {
            let clen = usize::from(u16_at(t, p + 20)?);
            if p + 22 + clen <= t.len() {
                return Some(p);
            }
        }
        if p == 0 {
            return None;
        }
        p -= 1;
    }
}
