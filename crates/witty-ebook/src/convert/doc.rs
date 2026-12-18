//! Word 97-2003: the text of a file through its piece table, read from the compound-file
//! container old Office files use.
//!
//! Every sector number and chain comes from the file: each is checked, and each chain has a length
//! it can't walk past, so a loop in a chain just ends.

use std::collections::HashMap;

use super::Conv;
use crate::error::{Error, Result};
use crate::limits::*;
use crate::markup::{cp1252, push_xml_text};

const FREE: u32 = 0xFFFF_FFFF;
const END: u32 = 0xFFFF_FFFE;
/// Directory entries read from a container.
const MAX_DIR_ENTRIES: usize = 65536;
/// Hops through the chain of FAT sector lists.
const MAX_DIFAT_HOPS: usize = 1 << 16;
/// Size of a sector of the mini stream, in bytes.
const MINI_SECTOR: usize = 64;

fn u16le(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at.checked_add(2)?)?.try_into().ok()?))
}
fn u32le(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
fn u64le(d: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

struct Ole<'a> {
    data: &'a [u8],
    sector: usize,
    fat: Vec<u32>,
    entries: HashMap<String, (u32, u64)>,
    cutoff: u64,
    mini: Vec<u8>,
    mini_fat: Vec<u32>,
}

impl<'a> Ole<'a> {
    fn open(d: &'a [u8]) -> Result<Ole<'a>> {
        if d.len() < 512 || !d.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
            return Err(Error::NotABook);
        }
        let shift = u16le(d, 30).ok_or(Error::Damaged)?;
        if shift != 9 && shift != 12 {
            return Err(Error::Damaged);
        }
        let mut o = Ole {
            data: d,
            sector: 1 << shift,
            fat: Vec::new(),
            entries: HashMap::new(),
            cutoff: 0,
            mini: Vec::new(),
            mini_fat: Vec::new(),
        };
        let fat_sectors = u32le(d, 44).ok_or(Error::Damaged)? as usize;
        let dir_start = u32le(d, 48).ok_or(Error::Damaged)?;
        if fat_sectors == 0 || fat_sectors > d.len() / o.sector + 1 {
            return Err(Error::Damaged);
        }
        // The first 109 FAT sector numbers are in the header, the rest in a chain.
        let mut difat: Vec<u32> = Vec::new();
        for i in 0..109 {
            if difat.len() >= fat_sectors {
                break;
            }
            difat.push(u32le(d, 76 + i * 4).ok_or(Error::Damaged)?);
        }
        let mut next = u32le(d, 68).ok_or(Error::Damaged)?;
        let mut hops = 0;
        while next != END && next != FREE && difat.len() < fat_sectors && hops < MAX_DIFAT_HOPS {
            let Some(s) = o.sector_at(next) else { break };
            for k in (0..s.len().saturating_sub(4)).step_by(4) {
                if let Some(v) = u32le(s, k) {
                    difat.push(v);
                }
            }
            next = u32le(s, s.len() - 4).ok_or(Error::Damaged)?;
            hops += 1;
        }
        difat.truncate(fat_sectors);
        let mut fat = Vec::new();
        for n in difat {
            let Some(s) = o.sector_at(n) else { continue };
            for k in (0..s.len()).step_by(4) {
                if let Some(v) = u32le(s, k) {
                    fat.push(v);
                }
            }
        }
        o.fat = fat;
        let dir = o.chain(dir_start, 1 << 30)?;
        o.cutoff = u64::from(u32le(d, 56).ok_or(Error::Damaged)?);
        let mut mini_root = (0u32, 0u64);
        let mut i = 0;
        while i + 128 <= dir.len() && i < 128 * MAX_DIR_ENTRIES {
            let e = &dir[i..i + 128];
            i += 128;
            let name_len = usize::from(u16le(e, 64).unwrap_or(0));
            if !(2..=64).contains(&name_len) {
                continue;
            }
            let mut name = String::new();
            let mut k = 0;
            while k + 1 < name_len.saturating_sub(2) {
                let u = u16le(e, k).unwrap_or(0);
                name.push(char::from_u32(u32::from(u)).unwrap_or('\u{FFFD}'));
                k += 2;
            }
            let entry = (u32le(e, 116).unwrap_or(0), u64le(e, 120).unwrap_or(0));
            if e[66] == 5 {
                // The root entry: its data is the mini stream.
                mini_root = entry;
                continue;
            }
            o.entries.insert(name, entry);
        }
        if mini_root.1 > 0 && mini_root.1 <= MAX_ENTRY as u64 {
            if let Ok(mini) = o.chain(mini_root.0, MAX_ENTRY) {
                let n = (mini.len() as u64).min(mini_root.1) as usize;
                o.mini = mini[..n].to_vec();
            }
            if let Ok(raw) = o.chain(u32le(d, 60).ok_or(Error::Damaged)?, MAX_ENTRY) {
                o.mini_fat = raw.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            }
        }
        Ok(o)
    }

    fn sector_at(&self, n: u32) -> Option<&'a [u8]> {
        if n >= 0xFFFF_FFFA {
            return None;
        }
        let off = (n as usize).checked_add(1)?.checked_mul(self.sector)?;
        self.data.get(off..off.checked_add(self.sector)?)
    }

    /// A stream kept in the mini stream.
    fn mini_chain(&self, start: u32, size: u64) -> Result<Vec<u8>> {
        let mut out: Vec<u8> = Vec::new();
        let mut hops = 0;
        let mut n = start;
        while n != END && n != FREE && (out.len() as u64) < size {
            let off = (n as usize).checked_mul(MINI_SECTOR).ok_or(Error::Damaged)?;
            if off + MINI_SECTOR > self.mini.len() || (n as usize) >= self.mini_fat.len() {
                break;
            }
            out.extend_from_slice(&self.mini[off..off + MINI_SECTOR]);
            hops += 1;
            if hops > self.mini_fat.len() {
                return Err(Error::Damaged);
            }
            n = self.mini_fat[n as usize];
        }
        out.truncate(size.min(usize::MAX as u64) as usize);
        Ok(out)
    }

    fn chain(&self, start: u32, limit: usize) -> Result<Vec<u8>> {
        let mut out: Vec<u8> = Vec::new();
        let mut seen = 0usize;
        let mut n = start;
        while n != END && n != FREE {
            let s = match self.sector_at(n) {
                Some(s) if (n as usize) < self.fat.len() => s,
                _ => {
                    if !out.is_empty() {
                        return Ok(out);
                    }
                    return Err(Error::Damaged);
                }
            };
            out.extend_from_slice(s);
            if out.len() > limit {
                return Err(Error::TooBig);
            }
            seen += 1;
            if seen > self.data.len() / self.sector + 1 {
                return Err(Error::Damaged);
            }
            n = self.fat[n as usize];
        }
        Ok(out)
    }

    fn stream(&self, name: &str) -> Result<Vec<u8>> {
        let &(start, size) = self.entries.get(name).ok_or(Error::NotABook)?;
        if size > MAX_ENTRY as u64 {
            return Err(Error::TooBig);
        }
        if size < self.cutoff {
            return self.mini_chain(start, size);
        }
        let mut b = self.chain(start, MAX_ENTRY)?;
        b.truncate(size as usize);
        Ok(b)
    }
}

/// Reads the text of a Word 97-2003 file through its piece table.
pub(super) fn from_doc(d: &[u8]) -> Result<Conv> {
    let o = Ole::open(d)?;
    let word = o.stream("WordDocument")?;
    if word.len() < 0x200 || u16le(&word, 0) != Some(0xA5EC) {
        return Err(Error::NotABook);
    }
    let flags = u16le(&word, 0x0A).ok_or(Error::Damaged)?;
    if flags & 0x0100 != 0 {
        return Err(Error::Encrypted);
    }
    let table = o.stream(if flags & 0x0200 != 0 { "1Table" } else { "0Table" })?;
    let clx_off = u32le(&word, 0x01A2).ok_or(Error::Damaged)? as usize;
    let clx_len = u32le(&word, 0x01A6).ok_or(Error::Damaged)? as usize;
    let clx_end = clx_off.checked_add(clx_len).ok_or(Error::Damaged)?;
    if clx_len == 0 || clx_end > table.len() {
        return Err(Error::Damaged);
    }
    let clx = &table[clx_off..clx_end];
    // Formatting runs may come first; the piece table starts with 2.
    let mut i = 0usize;
    while i < clx.len() && clx[i] == 1 {
        if i + 3 > clx.len() {
            return Err(Error::Damaged);
        }
        i += 3 + usize::from(u16le(clx, i + 1).ok_or(Error::Damaged)?);
    }
    if i + 5 > clx.len() || clx[i] != 2 {
        return Err(Error::Damaged);
    }
    let size = u32le(clx, i + 1).ok_or(Error::Damaged)? as usize;
    let plc = &clx[i + 5..];
    if size < 16 || size > plc.len() {
        return Err(Error::Damaged);
    }
    let plc = &plc[..size];
    let n = (size - 4) / 12;
    let mut text = String::new();
    for p in 0..n {
        let cp_a = u32le(plc, p * 4).ok_or(Error::Damaged)? as usize;
        let cp_b = u32le(plc, (p + 1) * 4).ok_or(Error::Damaged)? as usize;
        let Some(pcd) = plc.get((n + 1) * 4 + p * 8..) else { break };
        let Some(fc) = u32le(pcd, 2) else { break };
        let compressed = fc & 0x4000_0000 != 0;
        let fc = (fc & 0x3FFF_FFFF) as usize;
        let count = cp_b.wrapping_sub(cp_a);
        if cp_b <= cp_a || count > MAX_BOOK_TEXT {
            continue;
        }
        if compressed {
            let start = fc / 2;
            if start + count > word.len() {
                continue;
            }
            text.push_str(&cp1252(&word[start..start + count]));
        } else {
            if fc + count * 2 > word.len() {
                continue;
            }
            for k in 0..count {
                let u = u16le(&word, fc + k * 2).unwrap_or(0);
                text.push(char::from_u32(u32::from(u)).unwrap_or('\u{FFFD}'));
            }
        }
        if text.len() > MAX_BOOK_TEXT {
            return Err(Error::TooBig);
        }
    }
    let mut b = Conv::default();
    let mut body = String::new();
    let mut depth = 0usize;
    let mut para = String::new();
    let flush = |para: &mut String, body: &mut String, b: &mut Conv| {
        let s = para.trim();
        if !s.is_empty() {
            body.push_str("<p>");
            push_xml_text(body, s);
            body.push_str("</p>");
            if body.len() > TEXT_CHUNK {
                b.add_chapter("", body);
                body.clear();
            }
        }
        para.clear();
    };
    for r in text.chars() {
        match r {
            '\u{13}' => depth += 1, // the start of a field: its code is not text
            '\u{14}' | '\u{15}' => depth = depth.saturating_sub(1),
            '\r' | '\u{07}' | '\u{0C}' => {
                if depth == 0 {
                    flush(&mut para, &mut body, &mut b);
                }
            }
            '\u{0B}' => {
                if depth == 0 {
                    para.push(' ');
                }
            }
            c => {
                if depth == 0 && c >= ' ' {
                    para.push(c);
                }
            }
        }
    }
    flush(&mut para, &mut body, &mut b);
    b.add_chapter("", &body);
    Ok(b)
}
