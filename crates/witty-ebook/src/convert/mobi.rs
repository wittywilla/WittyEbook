//! Kindle and Palm books: a Palm database whose records hold the compressed text and, after it, the
//! pictures. Older books are one long HTML file; KF8 (AZW3) is many, the pieces of each stored
//! apart. Both read well enough as text in order.

use std::collections::HashMap;

use super::Conv;
use crate::error::{Error, Result};
use crate::limits::*;
use crate::markup::cp1252;
use crate::sanitize::{Env, sanitize};

/// Entries of the extra header (EXTH) that are read.
const MAX_EXTH: usize = 4096;
/// One EXTH value is read up to this size, in bytes.
const MAX_EXTH_VALUE: usize = 1 << 20;
/// A PalmDOC text record unpacks to at most this, in bytes: records are 4 KiB by design, so
/// anything far larger is not a book.
const MAX_PALM_RECORD: usize = 1 << 20;
/// A Huffman-compressed record unpacks to at most this, in bytes.
const MAX_HUFF_RECORD: usize = 4 << 20;
/// The records of Huffman tables a book may have.
const MAX_HUFF_RECORDS: usize = 512;
/// Entries in a Huffman dictionary.
const MAX_HUFF_DICT: usize = 1 << 24;
/// How deep a dictionary entry may refer to another.
const MAX_HUFF_DEPTH: usize = 32;
/// A title in the header is at most this long, in bytes.
const MAX_TITLE: usize = 4096;

fn be16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(d.get(at..at.checked_add(2)?)?.try_into().ok()?))
}
fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

struct Palm<'a> {
    data: &'a [u8],
    offsets: Vec<usize>,
    typ: [u8; 8],
}

impl<'a> Palm<'a> {
    fn read(d: &'a [u8]) -> Result<Palm<'a>> {
        if d.len() < 78 {
            return Err(Error::NotABook);
        }
        let n = usize::from(be16(d, 76).ok_or(Error::Damaged)?);
        if n == 0 || n > MAX_RECORDS || 78 + n * 8 > d.len() {
            return Err(Error::Damaged);
        }
        let mut offsets = vec![0usize; n + 1];
        for i in 0..n {
            let o = be32(d, 78 + i * 8).ok_or(Error::Damaged)? as usize;
            if o > d.len() || (i > 0 && o < offsets[i - 1]) {
                return Err(Error::Damaged);
            }
            offsets[i] = o;
        }
        offsets[n] = d.len();
        let mut typ = [0u8; 8];
        typ.copy_from_slice(&d[60..68]);
        Ok(Palm { data: d, offsets, typ })
    }

    fn record(&self, i: isize) -> Option<&'a [u8]> {
        if i < 0 || (i as usize) + 1 >= self.offsets.len() {
            return None;
        }
        self.data.get(self.offsets[i as usize]..self.offsets[i as usize + 1])
    }

    fn count(&self) -> usize {
        self.offsets.len() - 1
    }
}

#[derive(Default)]
struct Header {
    compression: u16,
    encryption: u16,
    text_records: usize,
    encoding: u32,
    version: u32,
    first_image: usize,
    huff_rec: usize,
    huff_count: usize,
    extra_flags: u16,
    title_off: usize,
    title_len: usize,
    exth: HashMap<u32, Vec<u8>>,
    is_mobi: bool,
}

fn parse_header(rec: &[u8]) -> Result<Header> {
    if rec.len() < 16 {
        return Err(Error::Damaged);
    }
    let mut h = Header {
        compression: be16(rec, 0).unwrap_or(0),
        text_records: usize::from(be16(rec, 8).unwrap_or(0)),
        encryption: be16(rec, 12).unwrap_or(0),
        ..Header::default()
    };
    if rec.len() < 16 + 8 || &rec[16..20] != b"MOBI" {
        return Ok(h); // a plain Palm document
    }
    h.is_mobi = true;
    let mobi_len = be32(rec, 20).unwrap_or(0) as usize;
    let u32at = |off: usize| be32(rec, off).unwrap_or(0);
    h.encoding = u32at(28);
    h.version = u32at(36);
    h.first_image = u32at(108) as usize;
    h.title_off = u32at(84) as usize;
    h.title_len = u32at(88) as usize;
    h.huff_rec = u32at(112) as usize;
    h.huff_count = u32at(116) as usize;
    if mobi_len >= 228 && 16 + 228 <= rec.len() {
        h.extra_flags = be16(rec, 16 + 226).unwrap_or(0);
    }
    if u32at(128) & 0x40 != 0 {
        read_exth(&mut h, rec, mobi_len);
    }
    Ok(h)
}

fn read_exth(h: &mut Header, rec: &[u8], mobi_len: usize) {
    let at = 16 + mobi_len;
    if at + 12 > rec.len() || &rec[at..at + 4] != b"EXTH" {
        return;
    }
    let count = be32(rec, at + 8).unwrap_or(0) as usize;
    let mut off = at + 12;
    let mut i = 0;
    while i < count && i < MAX_EXTH && off + 8 <= rec.len() {
        let typ = be32(rec, off).unwrap_or(0);
        let size = be32(rec, off + 4).unwrap_or(0) as usize;
        if size < 8 || off + size > rec.len() {
            return;
        }
        h.exth.entry(typ).or_insert_with(|| rec[off + 8..off + size].to_vec());
        off += size;
        i += 1;
    }
}

impl Header {
    fn exth_int(&self, typ: u32) -> Option<usize> {
        let b = self.exth.get(&typ)?;
        if b.len() != 4 {
            return None;
        }
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }

    fn exth_text(&self, typ: u32) -> String {
        match self.exth.get(&typ) {
            Some(b) if !b.is_empty() && b.len() <= MAX_EXTH_VALUE => text_in(b, self.encoding).trim().to_string(),
            _ => String::new(),
        }
    }
}

fn text_in(b: &[u8], enc: u32) -> String {
    if enc == 65001 { String::from_utf8_lossy(b).into_owned() } else { cp1252(b) }
}

/// The title, author, description, date and language a Kindle book's first record says.
fn fill_details(book: &mut Conv, first: &Header, rec0: &[u8]) {
    if first.is_mobi {
        if first.title_off > 0 && first.title_len > 0 && first.title_off + first.title_len <= rec0.len() && first.title_len < MAX_TITLE {
            book.title = text_in(&rec0[first.title_off..first.title_off + first.title_len], first.encoding);
        }
        book.author = first.exth_text(100);
        book.description = super::strip_angle(&first.exth_text(103));
        book.date = first.exth_text(106);
        let t = first.exth_text(503);
        if !t.is_empty() {
            book.title = t;
        }
        book.language = first.exth_text(524);
    }
}

/// A Kindle or Palm book's details from the start of the file alone (its record list and first
/// record), for the scan: the text isn't unpacked. A book whose first record isn't within `d` is
/// [`Error::TooBig`], and one with copy protection [`Error::Protected`].
pub(super) fn details(d: &[u8]) -> Result<Conv> {
    if d.starts_with(&[0xEA, b'D', b'R', b'M', b'I', b'O', b'N', 0xEE]) {
        return Err(Error::Protected);
    }
    if d.len() < 78 {
        return Err(Error::NotABook);
    }
    if &d[60..68] != b"BOOKMOBI" && &d[60..68] != b"TEXtREAd" {
        return Err(Error::NotABook);
    }
    let n = usize::from(be16(d, 76).ok_or(Error::Damaged)?);
    if n == 0 || n > MAX_RECORDS {
        return Err(Error::Damaged);
    }
    let start = be32(d, 78).ok_or(Error::TooBig)? as usize;
    let end = if n > 1 { be32(d, 86).ok_or(Error::TooBig)? as usize } else { usize::MAX };
    if start > end {
        return Err(Error::Damaged);
    }
    // The first record has to be in what was read.
    let rec0 = d.get(start..end.min(d.len())).filter(|_| end <= d.len()).ok_or(Error::TooBig)?;
    let first = parse_header(rec0)?;
    if first.encryption != 0 {
        return Err(Error::Protected);
    }
    let mut book = Conv::default();
    fill_details(&mut book, &first, rec0);
    Ok(book)
}

/// Reads a Kindle or Palm book. A book with copy protection stops here.
pub(super) fn from_mobi(d: &[u8]) -> Result<Conv> {
    if d.starts_with(&[0xEA, b'D', b'R', b'M', b'I', b'O', b'N', 0xEE]) {
        return Err(Error::Protected); // Kindle's newer protected format
    }
    let db = Palm::read(d)?;
    if &db.typ != b"BOOKMOBI" && &db.typ != b"TEXtREAd" {
        return Err(Error::NotABook);
    }
    let rec0 = db.record(0).ok_or(Error::Damaged)?;
    let first = parse_header(rec0)?;
    if first.encryption != 0 {
        return Err(Error::Protected);
    }
    // A book with both editions keeps KF8 after a boundary record; it reads better.
    let mut section = None;
    let mut base: isize = 0;
    if let Some(b) = first.exth_int(121)
        && b > 0
        && b < db.count()
        && let Some(rec) = db.record(b as isize)
        && let Ok(h) = parse_header(rec)
        && h.is_mobi
        && h.version >= 8
    {
        if h.encryption != 0 {
            return Err(Error::Protected);
        }
        section = Some(h);
        base = b as isize;
    }
    let sec = section.as_ref().unwrap_or(&first);
    let text = mobi_text(&db, sec, base)?;
    let mut book = Conv::default();
    fill_details(&mut book, &first, rec0);
    // Pictures are found by record number, from the first image record on.
    let mut pics = Pics { db: &db, image_base: first.first_image, stored: HashMap::new(), book: &mut book };
    let cover_n = first.exth_int(201);
    let cover = cover_n.map(|n| pics.image(n)).unwrap_or_default();
    let mut parts: Vec<String> = Vec::new();
    if first.is_mobi && sec.version >= 8 {
        parts = kf8_parts(&text);
    } else {
        for p in split_page_breaks(&text, MAX_CHAPTERS) {
            parts.push(p.to_string());
        }
    }
    let mut bodies = Vec::new();
    for part in &parts {
        bodies.push(sanitize(part, &mut pics, MAX_BOOK_TEXT));
    }
    drop(pics);
    if cover_n.is_some() {
        book.cover = cover;
    }
    for body in bodies {
        book.add_chapter("", &body);
    }
    Ok(book)
}

struct Pics<'a, 'b> {
    db: &'a Palm<'a>,
    image_base: usize,
    stored: HashMap<usize, String>,
    book: &'b mut Conv,
}

impl Pics<'_, '_> {
    fn image(&mut self, n: usize) -> String {
        if let Some(name) = self.stored.get(&n) {
            return name.clone();
        }
        let mut name = String::new();
        if self.image_base > 0
            && self.image_base.saturating_add(n) < self.db.count()
            && let Some(rec) = self.db.record((self.image_base + n) as isize)
            && !rec.is_empty()
        {
            name = self.book.add_image(rec.to_vec());
        }
        self.stored.insert(n, name.clone());
        name
    }
}

impl Env for Pics<'_, '_> {
    fn image(&mut self, src: &str, _: usize) -> Option<String> {
        let n: usize = if let Some(v) = src.strip_prefix("recindex:") {
            let v: i64 = v.parse().ok()?;
            if v <= 0 {
                return None;
            }
            (v - 1) as usize
        } else if let Some(code) = src.strip_prefix("kindle:embed:") {
            let code = code.split('?').next().unwrap_or("");
            let v = i64::from_str_radix(code, 32).ok()?;
            if v <= 0 || v > i64::from(i32::MAX) {
                return None;
            }
            (v - 1) as usize
        } else {
            return None;
        };
        let name = Pics::image(self, n);
        if name.is_empty() { None } else { Some(format!("images/{name}")) }
    }
    fn anchors(&self) -> bool {
        false
    }
}

/// Cuts the text at each `<mbp:pagebreak/>`, at most `max` pieces (the last one holding the rest).
fn split_page_breaks(text: &str, max: usize) -> Vec<&str> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut last = 0;
    let mut i = 0;
    while i < b.len() && out.len() + 1 < max {
        let Some(k) = b[i..].iter().position(|&c| c == b'<') else { break };
        let at = i + k;
        // `<\s*mbp:pagebreak\s*/?\s*>`
        let mut j = at + 1;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        let name = b"mbp:pagebreak";
        if b.len() >= j + name.len() && b[j..j + name.len()].eq_ignore_ascii_case(name) {
            let mut e = j + name.len();
            while e < b.len() && b[e].is_ascii_whitespace() {
                e += 1;
            }
            if e < b.len() && b[e] == b'/' {
                e += 1;
                while e < b.len() && b[e].is_ascii_whitespace() {
                    e += 1;
                }
            }
            if e < b.len() && b[e] == b'>' {
                out.push(&text[last..at]);
                last = e + 1;
                i = e + 1;
                continue;
            }
        }
        i = at + 1;
    }
    out.push(&text[last..]);
    out
}

/// Cuts KF8's text at the start of each of its HTML files.
fn kf8_parts(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let low = text.to_ascii_lowercase();
    let lb = low.as_bytes();
    let mut starts: Vec<usize> = Vec::new();
    let mut last: i64 = -(1 << 30);
    let mut found = 0;
    let mut i = 0;
    while i < b.len() && found < MAX_CHAPTERS {
        let Some(k) = b[i..].iter().position(|&c| c == b'<') else { break };
        let at = i + k;
        let m = if lb[at..].starts_with(b"<?xml") {
            lb[at..].iter().position(|&c| c == b'>').filter(|&e| e >= 1 && lb[at + e - 1] == b'?').map(|e| at + e + 1)
        } else if lb[at..].starts_with(b"<!doctype") {
            // `<!doctype[^>]*>\s*<html`
            lb[at..].iter().position(|&c| c == b'>').and_then(|e| {
                let mut j = at + e + 1;
                while j < lb.len() && lb[j].is_ascii_whitespace() {
                    j += 1;
                }
                lb[j..].starts_with(b"<html").then_some(j + 5)
            })
        } else if lb[at..].starts_with(b"<html") && lb.get(at + 5).is_some_and(|c| c.is_ascii_whitespace() || *c == b'>') {
            Some(at + 5)
        } else {
            None
        };
        match m {
            Some(end) => {
                found += 1;
                // A declaration and its html tag start the same file.
                if at as i64 - last > 400 {
                    starts.push(at);
                }
                last = at as i64;
                i = end.max(at + 1);
            }
            None => i = at + 1,
        }
    }
    if starts.is_empty() {
        return vec![text.to_string()];
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(text.len());
        out.push(text[s..end].to_string());
    }
    out
}

/// Unpacks the text records of a section.
fn mobi_text(db: &Palm<'_>, h: &Header, base: isize) -> Result<String> {
    if h.text_records == 0 || base as usize + h.text_records > db.count() {
        return Err(Error::Damaged);
    }
    let mut huff = None;
    if h.compression == 17480 {
        huff = Some(Huff::new(db, base + h.huff_rec as isize, h.huff_count)?);
    }
    let mut out: Vec<u8> = Vec::new();
    for i in 1..=h.text_records {
        let Some(rec) = db.record(base + i as isize) else { break };
        let rec = &rec[..rec.len() - trailing(rec, h.extra_flags)];
        let part: Vec<u8> = match h.compression {
            1 => rec.to_vec(),
            2 => palm_decompress(rec)?,
            17480 => huff.as_mut().ok_or(Error::Damaged)?.decode(rec, 0)?,
            _ => return Err(Error::Unsupported),
        };
        if out.len() + part.len() > MAX_BOOK_TEXT {
            return Err(Error::TooBig);
        }
        out.extend_from_slice(&part);
    }
    Ok(text_in(&out, h.encoding))
}

/// The size of the extra data at the end of a text record, which the flags in the header say to
/// expect.
fn trailing(rec: &[u8], flags: u16) -> usize {
    let mut total = 0usize;
    for bit in (1..=15).rev() {
        if flags & (1 << bit) == 0 {
            continue;
        }
        if rec.len() <= total {
            return rec.len();
        }
        let end = rec.len() - total;
        // A variable-length number read backwards, each byte's top bit ending it.
        let mut size = 0usize;
        let mut shift = 0;
        let mut k = 0;
        while k < 4 && k < end {
            let b = rec[end - 1 - k];
            size |= usize::from(b & 0x7F) << shift;
            shift += 7;
            if b & 0x80 != 0 {
                break;
            }
            k += 1;
        }
        total += size;
    }
    if flags & 1 != 0 && rec.len() > total {
        let end = rec.len() - total;
        total += usize::from(rec[end - 1] & 3) + 1;
    }
    total.min(rec.len())
}

/// Undoes PalmDOC's simple compression.
pub(crate) fn palm_decompress(input: &[u8]) -> Result<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity((input.len() * 2).min(MAX_PALM_RECORD));
    let mut i = 0;
    while i < input.len() {
        let c = input[i];
        i += 1;
        match c {
            0 | 0x09..=0x7F => out.push(c),
            0x01..=0x08 => {
                let n = usize::from(c);
                if i + n > input.len() {
                    return Ok(out);
                }
                out.extend_from_slice(&input[i..i + n]);
                i += n;
            }
            0x80..=0xBF => {
                if i >= input.len() {
                    return Ok(out);
                }
                let v = usize::from(c) << 8 | usize::from(input[i]);
                i += 1;
                let dist = (v & 0x3FFF) >> 3;
                let length = (v & 7) + 3;
                if dist == 0 || dist > out.len() {
                    return Err(Error::Damaged);
                }
                for _ in 0..length {
                    out.push(out[out.len() - dist]);
                }
            }
            _ => {
                out.push(b' ');
                out.push(c ^ 0x80);
            }
        }
        if out.len() > MAX_PALM_RECORD {
            return Err(Error::Damaged);
        }
    }
    Ok(out)
}

/// Undoes the Huffman compression most Kindle books of the mid-2000s to 2010s use (HUFF and CDIC
/// records). Dictionary entries may themselves be compressed: they are unpacked once, the first
/// time they are used, and an entry that needs itself is refused.
struct Huff {
    cache_len: [u32; 256],
    cache_term: [bool; 256],
    cache_max: [u64; 256],
    min_code: [u64; 33],
    max_code: [u64; 33],
    dict: Vec<HuffEntry>,
}

struct HuffEntry {
    data: Vec<u8>,
    plain: bool,
    working: bool,
}

impl Huff {
    fn new(db: &Palm<'_>, first: isize, count: usize) -> Result<Huff> {
        if !(2..=MAX_HUFF_RECORDS).contains(&count) {
            return Err(Error::Damaged);
        }
        let rec = db.record(first).ok_or(Error::Damaged)?;
        if rec.len() < 16 || &rec[..4] != b"HUFF" {
            return Err(Error::Damaged);
        }
        let cache_off = be32(rec, 8).ok_or(Error::Damaged)? as usize;
        let base_off = be32(rec, 12).ok_or(Error::Damaged)? as usize;
        if cache_off + 1024 > rec.len() || base_off + 512 > rec.len() {
            return Err(Error::Damaged);
        }
        let mut h = Huff {
            cache_len: [0; 256],
            cache_term: [false; 256],
            cache_max: [0; 256],
            min_code: [0; 33],
            max_code: [0; 33],
            dict: Vec::new(),
        };
        for i in 0..256 {
            let v = be32(rec, cache_off + i * 4).ok_or(Error::Damaged)?;
            let code_len = v & 0x1F;
            if code_len == 0 {
                return Err(Error::Damaged);
            }
            h.cache_len[i] = code_len;
            h.cache_term[i] = v & 0x80 != 0;
            h.cache_max[i] = ((u64::from(v >> 8) + 1) << (32 - code_len)) - 1;
        }
        for l in 1..=32usize {
            let a = u64::from(be32(rec, base_off + (l - 1) * 8).ok_or(Error::Damaged)?);
            let b = u64::from(be32(rec, base_off + (l - 1) * 8 + 4).ok_or(Error::Damaged)?);
            h.min_code[l] = a << (32 - l);
            h.max_code[l] = ((b + 1) << (32 - l)) - 1;
        }
        for r in first + 1..first + count as isize {
            let c = db.record(r).ok_or(Error::Damaged)?;
            if c.len() < 16 || &c[..4] != b"CDIC" {
                return Err(Error::Damaged);
            }
            let entries = be32(c, 8).ok_or(Error::Damaged)? as usize;
            let bits = be32(c, 12).ok_or(Error::Damaged)? as usize;
            if !(1..=24).contains(&bits) {
                return Err(Error::Damaged);
            }
            let n = (1usize << bits).min(entries.saturating_sub(h.dict.len()));
            let mut i = 0;
            while i < n && 16 + i * 2 + 2 <= c.len() {
                let off = 16 + usize::from(be16(c, 16 + i * 2).ok_or(Error::Damaged)?);
                if off + 2 > c.len() {
                    h.dict.push(HuffEntry { data: Vec::new(), plain: true, working: false });
                    i += 1;
                    continue;
                }
                let v = be16(c, off).ok_or(Error::Damaged)?;
                let end = (off + 2 + usize::from(v & 0x7FFF)).min(c.len());
                h.dict.push(HuffEntry { data: c[off + 2..end].to_vec(), plain: v & 0x8000 != 0, working: false });
                i += 1;
            }
            if h.dict.len() > MAX_HUFF_DICT {
                return Err(Error::Damaged);
            }
        }
        Ok(h)
    }

    fn decode(&mut self, input: &[u8], depth: usize) -> Result<Vec<u8>> {
        if depth > MAX_HUFF_DEPTH {
            return Err(Error::Damaged);
        }
        let mut out: Vec<u8> = Vec::new();
        let mut bits_left = input.len() as i64 * 8;
        // A 32-bit look at the bits at position `bit`; past the end reads as zeros.
        let peek = |bit: usize| -> u64 {
            let mut v: u64 = 0;
            let at = bit / 8;
            for k in 0..5 {
                v <<= 8;
                if let Some(&byte) = input.get(at + k) {
                    v |= u64::from(byte);
                }
            }
            (v >> (8 - (bit % 8))) & 0xFFFF_FFFF
        };
        let mut bit = 0usize;
        loop {
            let code = peek(bit);
            let first = (code >> 24) as usize;
            let mut code_len = self.cache_len[first] as usize;
            let mut max_code = self.cache_max[first];
            if !self.cache_term[first] {
                while code_len <= 32 && code < self.min_code[code_len] {
                    code_len += 1;
                }
                if code_len > 32 {
                    return Err(Error::Damaged);
                }
                max_code = self.max_code[code_len];
            }
            bit += code_len;
            bits_left -= code_len as i64;
            if bits_left < 0 {
                return Ok(out);
            }
            if max_code < code {
                return Err(Error::Damaged);
            }
            let idx = ((max_code - code) >> (32 - code_len)) as usize;
            if idx >= self.dict.len() {
                return Err(Error::Damaged);
            }
            if !self.dict[idx].plain {
                if self.dict[idx].working {
                    return Err(Error::Damaged);
                }
                self.dict[idx].working = true;
                let data = std::mem::take(&mut self.dict[idx].data);
                let plain = self.decode(&data, depth + 1);
                self.dict[idx].working = false;
                self.dict[idx].data = data;
                let plain = plain?;
                self.dict[idx].data = plain;
                self.dict[idx].plain = true;
            }
            out.extend_from_slice(&self.dict[idx].data);
            if out.len() > MAX_HUFF_RECORD {
                return Err(Error::Damaged);
            }
        }
    }
}
