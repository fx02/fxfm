//! Read-only ISO 9660 images (CD/DVD), with Rock Ridge and Joliet names.
//!
//! Only the directory records are read: the path tables are not needed. Rock Ridge on the
//! primary tree wins (POSIX names, modes, links), then a Joliet tree (long Unicode names),
//! then the plain primary tree. A UDF volume, when the image has one, is read instead
//! (`udf.rs`).

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use super::read::io_err;
use super::ArchiveError;

const SECTOR: u64 = 2048;
/// More entries than any real disc has; stops a crafted image from looping forever.
const MAX_ENTRIES: usize = 2_000_000;
const MAX_DEPTH: usize = 128;
/// A directory larger than this is treated as damaged.
const MAX_DIR_BYTES: u64 = 64 << 20;
/// Continuation areas (CE) followed for one record.
const MAX_CE: usize = 16;

/// One file, directory or link of the image.
#[derive(Debug, Clone)]
pub(crate) struct IsoEntry {
    /// Full inner path, `/`-separated, no leading `/`.
    pub path: String,
    pub is_dir: bool,
    /// Link target for a Rock Ridge symlink.
    pub link: Option<String>,
    pub size: u64,
    pub mtime: i64,
    pub mode: Option<u32>,
    /// `(byte offset, length)` of each extent, in order.
    pub extents: Vec<(u64, u64)>,
    /// Interleaved file (file unit size set): its data is not one run per extent.
    pub interleaved: bool,
}

fn corrupt(msg: &str) -> ArchiveError {
    ArchiveError::Corrupt(msg.to_string())
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

pub(super) struct Image {
    f: File,
    len: u64,
    block: u64,
}

impl Image {
    pub(super) fn open(path: &Path) -> Result<Image, ArchiveError> {
        let f = File::open(path).map_err(|e| io_err(&e, path))?;
        let len = f.metadata().map_err(|e| io_err(&e, path))?.len();
        Ok(Image {
            f,
            len,
            block: SECTOR,
        })
    }

    pub(super) fn read_at(
        &mut self,
        off: u64,
        len: u64,
        path: &Path,
    ) -> Result<Vec<u8>, ArchiveError> {
        if off.checked_add(len).is_none_or(|end| end > self.len) {
            return Err(corrupt("ISO image is truncated"));
        }
        let mut buf = vec![0u8; len as usize];
        self.f
            .seek(SeekFrom::Start(off))
            .and_then(|_| self.f.read_exact(&mut buf))
            .map_err(|e| io_err(&e, path))?;
        Ok(buf)
    }
}

/// Which tree is read and how its names are decoded.
#[derive(Clone, Copy, PartialEq)]
enum Names {
    Plain,
    Joliet,
    /// Rock Ridge, with `skip` bytes before the System Use entries of each record.
    RockRidge {
        skip: usize,
    },
}

/// A directory record, decoded.
struct Record {
    extent: u64,
    size: u64,
    flags: u8,
    interleaved: bool,
    mtime: i64,
    /// Raw name bytes (`[0]` is ".", `[1]` is "..").
    raw_name: Vec<u8>,
    /// Rock Ridge data found in the System Use area.
    rr: Rr,
}

#[derive(Default)]
struct Rr {
    name: Option<String>,
    mode: Option<u32>,
    mtime: Option<i64>,
    link: Option<String>,
    /// CL: this "file" is a relocated directory at that block.
    child: Option<u64>,
    /// RE: the relocated copy, listed again where it belongs (skip here).
    relocated: bool,
    /// SP: System Use Sharing Protocol is in use (only valid on the root ".").
    sp: Option<usize>,
    /// RR, PX or NM seen: the image uses Rock Ridge.
    any: bool,
}

const FLAG_DIR: u8 = 0x02;
const FLAG_ASSOCIATED: u8 = 0x04;
const FLAG_MULTI: u8 = 0x80;

/// Days from 1970-01-01 to `y-m-d` (proleptic Gregorian).
pub(super) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[allow(clippy::too_many_arguments)]
fn to_unix(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64, gmt_quarters: i8) -> i64 {
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return 0;
    }
    days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s - gmt_quarters as i64 * 900
}

/// The 7-byte recording date of a directory record (also Rock Ridge TF short form).
fn short_date(b: &[u8]) -> i64 {
    if b.len() < 7 || b[..6].iter().all(|&x| x == 0) {
        return 0;
    }
    to_unix(
        1900 + b[0] as i64,
        b[1] as i64,
        b[2] as i64,
        b[3] as i64,
        b[4] as i64,
        b[5] as i64,
        b[6] as i8,
    )
}

/// The 17-byte "YYYYMMDDHHMMSScc" + offset form (volume descriptors, TF long form).
fn long_date(b: &[u8]) -> i64 {
    if b.len() < 17 {
        return 0;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        std::str::from_utf8(&b[r]).ok()?.parse().ok()
    };
    match (
        num(0..4),
        num(4..6),
        num(6..8),
        num(8..10),
        num(10..12),
        num(12..14),
    ) {
        (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(s)) if y > 0 => {
            to_unix(y, mo, d, h, mi, s, b[16] as i8)
        }
        _ => 0,
    }
}

/// Parses the System Use entries in `area`; continuation areas are returned to be read.
fn parse_susp(
    area: &[u8],
    rr: &mut Rr,
    name_done: &mut bool,
    link: &mut LinkBuf,
) -> Option<(u64, u64, u64)> {
    let mut ce = None;
    let mut p = 0;
    while p + 4 <= area.len() {
        let sig = &area[p..p + 2];
        let len = area[p + 2] as usize;
        if len < 4 || p + len > area.len() {
            break;
        }
        let d = &area[p + 4..p + len];
        match sig {
            b"SP" if d.len() >= 3 && d[0] == 0xBE && d[1] == 0xEF => rr.sp = Some(d[2] as usize),
            b"RR" => rr.any = true,
            b"NM" if !d.is_empty() => {
                rr.any = true;
                let flags = d[0];
                if !*name_done {
                    let part = if flags & 0x02 != 0 {
                        "."
                    } else if flags & 0x04 != 0 {
                        ".."
                    } else {
                        ""
                    };
                    let name = rr.name.get_or_insert_with(String::new);
                    name.push_str(part);
                    name.push_str(&String::from_utf8_lossy(&d[1..]));
                    if flags & 0x01 == 0 {
                        *name_done = true;
                    }
                }
            }
            b"PX" if d.len() >= 4 => {
                rr.any = true;
                rr.mode = Some(le32(d, 0));
            }
            b"TF" if !d.is_empty() => {
                let flags = d[0];
                let long = flags & 0x80 != 0;
                let w = if long { 17 } else { 7 };
                // Order: creation, modify, access, ...; take modify.
                if flags & 0x02 != 0 {
                    let skip = usize::from(flags & 0x01 != 0);
                    let at = 1 + skip * w;
                    if d.len() >= at + w {
                        let t = &d[at..at + w];
                        rr.mtime = Some(if long { long_date(t) } else { short_date(t) });
                    }
                }
            }
            b"SL" if !d.is_empty() => {
                rr.any = true;
                link.add(&d[1..]);
            }
            b"CL" if d.len() >= 4 => rr.child = Some(le32(d, 0) as u64),
            b"RE" => rr.relocated = true,
            b"CE" if d.len() >= 20 => {
                ce = Some((le32(d, 0) as u64, le32(d, 8) as u64, le32(d, 16) as u64));
            }
            b"ST" => break,
            _ => {}
        }
        p += len;
    }
    ce
}

/// Collects SL components, which may span several SL entries.
#[derive(Default)]
struct LinkBuf {
    out: String,
    /// The last component continues in the next one.
    open: bool,
    seen: bool,
}

impl LinkBuf {
    fn add(&mut self, mut c: &[u8]) {
        self.seen = true;
        while c.len() >= 2 {
            let (flags, len) = (c[0], c[1] as usize);
            if c.len() < 2 + len {
                break;
            }
            let text = &c[2..2 + len];
            if !self.open && !self.out.is_empty() && !self.out.ends_with('/') {
                self.out.push('/');
            }
            if flags & 0x08 != 0 {
                self.out.clear();
                self.out.push('/');
            } else if flags & 0x02 != 0 {
                self.out.push('.');
            } else if flags & 0x04 != 0 {
                self.out.push_str("..");
            } else {
                self.out.push_str(&String::from_utf8_lossy(text));
            }
            self.open = flags & 0x01 != 0;
            c = &c[2 + len..];
        }
    }
}

fn parse_record(
    r: &[u8],
    names: Names,
    img: &mut Image,
    path: &Path,
) -> Result<Record, ArchiveError> {
    let name_len = r[32] as usize;
    if 33 + name_len > r.len() {
        return Err(corrupt("ISO directory record is damaged"));
    }
    let raw_name = r[33..33 + name_len].to_vec();
    let mut rec = Record {
        extent: le32(r, 2) as u64,
        size: le32(r, 10) as u64,
        flags: r[25],
        interleaved: r[26] != 0,
        mtime: short_date(&r[18..25]),
        raw_name,
        rr: Rr::default(),
    };
    let su_start = 33 + name_len + usize::from(name_len.is_multiple_of(2));
    let skip = match names {
        Names::RockRidge { skip } => skip,
        // The root "." is read before Rock Ridge is known.
        Names::Plain => 0,
        Names::Joliet => return Ok(rec),
    };
    if su_start + skip >= r.len() {
        return Ok(rec);
    }
    let mut name_done = false;
    let mut link = LinkBuf::default();
    let mut ce = parse_susp(
        &r[su_start + skip..],
        &mut rec.rr,
        &mut name_done,
        &mut link,
    );
    for _ in 0..MAX_CE {
        let Some((block, off, len)) = ce else { break };
        if len == 0 || len > SECTOR * 4 {
            break;
        }
        let area = img.read_at(block * img.block + off, len, path)?;
        ce = parse_susp(&area, &mut rec.rr, &mut name_done, &mut link);
    }
    if link.seen {
        rec.rr.link = Some(link.out);
    }
    Ok(rec)
}

/// Iterates the records of a directory extent; a zero length byte pads to the next sector.
fn dir_records(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut p = 0usize;
    while p < data.len() {
        let len = data[p] as usize;
        if len == 0 {
            p = (p / SECTOR as usize + 1) * SECTOR as usize;
            continue;
        }
        if len < 34 || p + len > data.len() {
            break;
        }
        out.push(&data[p..p + len]);
        p += len;
    }
    out
}

fn plain_name(raw: &[u8], joliet: bool) -> String {
    let mut s = if joliet {
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(raw).into_owned()
    };
    if let Some(i) = s.rfind(';') {
        if s[i + 1..].bytes().all(|b| b.is_ascii_digit()) {
            s.truncate(i);
        }
    }
    if !joliet && s.ends_with('.') {
        s.pop();
    }
    s
}

struct Walker<'a> {
    img: Image,
    names: Names,
    path: &'a Path,
    out: Vec<IsoEntry>,
    seen_dirs: HashSet<u64>,
    /// A Rock Ridge name (NM) was found.
    nm_seen: bool,
}

impl Walker<'_> {
    fn dir(
        &mut self,
        extent: u64,
        size: u64,
        prefix: &str,
        depth: usize,
    ) -> Result<(), ArchiveError> {
        if depth > MAX_DEPTH || !self.seen_dirs.insert(extent) {
            return Ok(());
        }
        if size > MAX_DIR_BYTES {
            return Err(corrupt("ISO directory is too large"));
        }
        let data = self.img.read_at(extent * self.img.block, size, self.path)?;
        // A file split over several records (each up to 4 GiB) has the multi-extent flag
        // on all but the last one.
        let mut pending: Option<IsoEntry> = None;
        let mut subdirs = Vec::new();
        for r in dir_records(&data) {
            let rec = parse_record(r, self.names, &mut self.img, self.path)?;
            if rec.raw_name == [0] || rec.raw_name == [1] {
                continue;
            }
            if rec.flags & FLAG_ASSOCIATED != 0 || rec.rr.relocated {
                continue;
            }
            self.nm_seen |= rec.rr.name.is_some();
            let name = match (self.names, &rec.rr.name) {
                (Names::RockRidge { .. }, Some(n)) => n.clone(),
                (Names::Joliet, _) => plain_name(&rec.raw_name, true),
                _ => plain_name(&rec.raw_name, false),
            };
            if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
                continue;
            }
            let full = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let mtime = rec.rr.mtime.unwrap_or(rec.mtime);
            if let Some(child) = rec.rr.child {
                // A relocated deep directory: its "." record says how big it is.
                let head = self.img.read_at(
                    child * self.img.block,
                    SECTOR.min(self.img.len),
                    self.path,
                )?;
                if head[0] as usize >= 34 {
                    let dot_size = le32(&head, 10) as u64;
                    subdirs.push((child, dot_size, full.clone()));
                }
                self.push(IsoEntry {
                    path: full,
                    is_dir: true,
                    link: None,
                    size: 0,
                    mtime,
                    mode: rec.rr.mode,
                    extents: Vec::new(),
                    interleaved: false,
                })?;
                continue;
            }
            let is_dir = rec.flags & FLAG_DIR != 0;
            if is_dir {
                subdirs.push((rec.extent, rec.size, full.clone()));
                self.push(IsoEntry {
                    path: full,
                    is_dir: true,
                    link: None,
                    size: 0,
                    mtime,
                    mode: rec.rr.mode,
                    extents: Vec::new(),
                    interleaved: false,
                })?;
                continue;
            }
            let extent = (rec.extent * self.img.block, rec.size);
            match pending.as_mut() {
                Some(p) if p.path == full => {
                    p.extents.push(extent);
                    p.size += rec.size;
                    p.interleaved |= rec.interleaved;
                }
                _ => {
                    if let Some(p) = pending.take() {
                        self.push(p)?;
                    }
                    pending = Some(IsoEntry {
                        path: full,
                        is_dir: false,
                        link: rec.rr.link.clone(),
                        size: if rec.rr.link.is_some() { 0 } else { rec.size },
                        mtime,
                        mode: rec.rr.mode,
                        extents: vec![extent],
                        interleaved: rec.interleaved,
                    });
                }
            }
            if rec.flags & FLAG_MULTI == 0 {
                if let Some(p) = pending.take() {
                    self.push(p)?;
                }
            }
        }
        if let Some(p) = pending.take() {
            self.push(p)?;
        }
        for (extent, size, full) in subdirs {
            self.dir(extent, size, &full, depth + 1)?;
        }
        Ok(())
    }

    fn push(&mut self, e: IsoEntry) -> Result<(), ArchiveError> {
        if self.out.len() >= MAX_ENTRIES {
            return Err(corrupt("ISO image has too many entries"));
        }
        self.out.push(e);
        Ok(())
    }
}

/// Reads every entry of the image at `path`.
pub(crate) fn walk(path: &Path) -> Result<Vec<IsoEntry>, ArchiveError> {
    let mut img = Image::open(path)?;
    let len = img.len;
    let mut primary: Option<Vec<u8>> = None;
    let mut joliet: Option<Vec<u8>> = None;
    let mut udf = false;
    // After the terminator only the UDF recognition sequence counts (file data may follow).
    let mut ended = false;
    for i in 16..16 + 64u64 {
        if (i + 1) * SECTOR > len {
            break;
        }
        let vd = img.read_at(i * SECTOR, SECTOR, path)?;
        match &vd[1..6] {
            b"CD001" if ended => {}
            b"CD001" if vd[0] == 255 => ended = true,
            b"CD001" => match vd[0] {
                1 if primary.is_none() => primary = Some(vd),
                2 if matches!(&vd[88..91], b"%/@" | b"%/C" | b"%/E") && joliet.is_none() => {
                    joliet = Some(vd)
                }
                // The UDF recognition sequence of a hybrid disc follows the terminator.
                _ => {}
            },
            b"BEA01" | b"NSR02" | b"NSR03" | b"TEA01" => udf = true,
            _ => {}
        }
    }
    // UDF holds the whole tree when present (DVDs, Windows install images keep only a README
    // in their ISO 9660 part); an UDF volume this reader cannot read falls back to ISO 9660.
    let udf_err = match udf.then(|| super::udf::walk(path)) {
        Some(Ok(entries)) if !entries.is_empty() => return Ok(entries),
        Some(Err(e)) => Some(e),
        _ => None,
    };
    let Some(pvd) = primary else {
        return Err(udf_err.unwrap_or_else(|| corrupt("not an ISO 9660 image")));
    };
    let block = u16::from_le_bytes([pvd[128], pvd[129]]) as u64;
    img.block = if matches!(block, 512 | 1024 | 2048) {
        block
    } else {
        SECTOR
    };
    let root_of = |vd: &[u8]| (le32(vd, 156 + 2) as u64, le32(vd, 156 + 10) as u64);
    let (p_extent, p_size) = root_of(&pvd);
    // Rock Ridge: the root's "." record carries SP (and usually RR/ER).
    let head = img.read_at(p_extent * img.block, img.block.min(p_size.max(34)), path)?;
    let mut names = Names::Plain;
    if let Some(dot) = dir_records(&head).first() {
        let rec = parse_record(dot, Names::Plain, &mut img, path)?;
        if let Some(skip) = rec.rr.sp {
            names = Names::RockRidge { skip };
        }
    }
    let mut w = Walker {
        img,
        names,
        path,
        out: Vec::new(),
        seen_dirs: HashSet::new(),
        nm_seen: false,
    };
    if names != Names::Plain {
        w.dir(p_extent, p_size, "", 0)?;
        // Rock Ridge without names (macOS hdiutil writes only modes): Joliet names are better.
        if w.nm_seen || joliet.is_none() {
            return Ok(w.out);
        }
    }
    let (extent, size) = match &joliet {
        Some(j) => {
            w.names = Names::Joliet;
            root_of(j)
        }
        None => (p_extent, p_size),
    };
    w.out.clear();
    w.seen_dirs.clear();
    w.dir(extent, size, "", 0)?;
    Ok(w.out)
}

/// Reads the data of one entry: its extents one after the other.
pub(crate) struct ExtentReader<'a> {
    f: &'a File,
    extents: std::iter::Copied<std::slice::Iter<'a, (u64, u64)>>,
    left: u64,
}

impl<'a> ExtentReader<'a> {
    pub(crate) fn new(f: &'a File, extents: &'a [(u64, u64)]) -> Self {
        ExtentReader {
            f,
            extents: extents.iter().copied(),
            left: 0,
        }
    }
}

impl Read for ExtentReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.left == 0 {
            let Some((off, len)) = self.extents.next() else {
                return Ok(0);
            };
            (&mut self.f).seek(SeekFrom::Start(off))?;
            self.left = len;
        }
        let want = buf.len().min(self.left as usize);
        let n = (&mut self.f).read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "ISO image is truncated",
            ));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// A small ISO 9660 writer for tests: Rock Ridge and/or Joliet, optional multi-extent files.
#[cfg(test)]
pub(crate) mod testimg {
    use std::collections::BTreeMap;
    use std::path::Path;

    use super::super::testutil::{Item, TEST_MTIME};

    #[derive(Clone, Copy)]
    pub struct Opts {
        pub rr: bool,
        pub joliet: bool,
        /// Split file data into records of at most this many bytes (multi-extent).
        pub split: Option<usize>,
    }

    pub fn make_iso(path: &Path, items: &[Item]) {
        make_iso_with(
            path,
            items,
            Opts {
                rr: true,
                joliet: true,
                split: None,
            },
            &[],
        );
    }

    enum Node {
        Dir,
        File(Vec<u8>),
        Link(String),
    }

    const B: usize = 2048;

    fn date() -> [u8; 7] {
        // 2023-11-14 22:13:20 UTC = TEST_MTIME
        assert_eq!(TEST_MTIME, 1_700_000_000);
        [123, 11, 14, 22, 13, 20, 0]
    }

    fn both32(v: u32) -> [u8; 8] {
        let mut b = [0u8; 8];
        b[..4].copy_from_slice(&v.to_le_bytes());
        b[4..].copy_from_slice(&v.to_be_bytes());
        b
    }

    fn record(name: &[u8], extent: u32, size: u32, flags: u8, su: &[u8]) -> Vec<u8> {
        let pad = usize::from(name.len().is_multiple_of(2));
        let mut len = 33 + name.len() + pad + su.len();
        len += len % 2;
        let mut r = vec![0u8; len];
        r[0] = len as u8;
        r[2..10].copy_from_slice(&both32(extent));
        r[10..18].copy_from_slice(&both32(size));
        r[18..25].copy_from_slice(&date());
        r[25] = flags;
        r[28] = 1;
        r[32] = name.len() as u8;
        r[33..33 + name.len()].copy_from_slice(name);
        let at = 33 + name.len() + pad;
        r[at..at + su.len()].copy_from_slice(su);
        r
    }

    fn rr_su(name: Option<&str>, mode: u32, link: Option<&str>, sp: bool) -> Vec<u8> {
        let mut su = Vec::new();
        if sp {
            su.extend_from_slice(&[b'S', b'P', 7, 1, 0xBE, 0xEF, 0]);
        }
        let mut px = vec![b'P', b'X', 36, 1];
        px.extend_from_slice(&both32(mode));
        px.extend_from_slice(&both32(1));
        px.extend_from_slice(&both32(0));
        px.extend_from_slice(&both32(0));
        su.extend_from_slice(&px);
        su.extend_from_slice(&[b'T', b'F', 12, 1, 0x02]);
        su.extend_from_slice(&date());
        if let Some(n) = name {
            su.extend_from_slice(&[b'N', b'M', 5 + n.len() as u8, 1, 0]);
            su.extend_from_slice(n.as_bytes());
        }
        if let Some(t) = link {
            let mut comps = Vec::new();
            for c in t.split('/') {
                match c {
                    "" => comps.extend_from_slice(&[0x08, 0]),
                    "." => comps.extend_from_slice(&[0x02, 0]),
                    ".." => comps.extend_from_slice(&[0x04, 0]),
                    c => {
                        comps.extend_from_slice(&[0, c.len() as u8]);
                        comps.extend_from_slice(c.as_bytes());
                    }
                }
            }
            su.extend_from_slice(&[b'S', b'L', 5 + comps.len() as u8, 1, 0]);
            su.extend_from_slice(&comps);
        }
        su
    }

    /// `links` are `(path, target)` Rock Ridge symlinks.
    pub fn make_iso_with(path: &Path, items: &[Item], o: Opts, links: &[(&str, &str)]) {
        let mut tree: BTreeMap<String, Node> = BTreeMap::new();
        tree.insert(String::new(), Node::Dir);
        let add_parents = |tree: &mut BTreeMap<String, Node>, p: &str| {
            let mut acc = String::new();
            for c in p.split('/').collect::<Vec<_>>().split_last().unwrap().1 {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(c);
                tree.entry(acc.clone()).or_insert(Node::Dir);
            }
        };
        for (p, data) in items {
            let p = p.trim_end_matches('/');
            add_parents(&mut tree, p);
            tree.insert(
                p.to_string(),
                data.map_or(Node::Dir, |d| Node::File(d.to_vec())),
            );
        }
        for (p, t) in links {
            add_parents(&mut tree, p);
            tree.insert(p.to_string(), Node::Link(t.to_string()));
        }
        let children = |dir: &str| -> Vec<String> {
            tree.keys()
                .filter(|k| {
                    !k.is_empty()
                        && match k.rfind('/') {
                            Some(i) => &k[..i] == dir,
                            None => dir.is_empty(),
                        }
                })
                .cloned()
                .collect()
        };
        let dirs: Vec<String> = tree
            .iter()
            .filter(|(_, n)| matches!(n, Node::Dir))
            .map(|(k, _)| k.clone())
            .collect();
        let base = |k: &str| k.rsplit('/').next().unwrap().to_string();
        let ids: BTreeMap<String, usize> = tree
            .keys()
            .cloned()
            .enumerate()
            .map(|(i, k)| (k, i))
            .collect();
        // Layout: 16 PVD, 17 SVD, 18 terminator, then directories (primary, Joliet), then data.
        // Directories get 4 sectors each, enough for the tests.
        let dir_sectors = 4usize;
        let mut next = 19usize;
        let mut p_ext = BTreeMap::new();
        let mut j_ext = BTreeMap::new();
        for d in &dirs {
            p_ext.insert(d.clone(), next);
            next += dir_sectors;
        }
        if o.joliet {
            for d in &dirs {
                j_ext.insert(d.clone(), next);
                next += dir_sectors;
            }
        }
        let mut data_ext: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
        let mut image_data: Vec<(usize, Vec<u8>)> = Vec::new();
        for (k, n) in &tree {
            if let Node::File(d) = n {
                let chunk = o.split.unwrap_or(usize::MAX).max(1);
                let mut parts = Vec::new();
                let mut rest: &[u8] = d;
                loop {
                    let take = rest.len().min(chunk);
                    parts.push((next, take));
                    image_data.push((next, rest[..take].to_vec()));
                    next += take.div_ceil(B).max(1);
                    rest = &rest[take..];
                    if rest.is_empty() {
                        break;
                    }
                }
                data_ext.insert(k.clone(), parts);
            }
        }
        let mut img = vec![0u8; next * B];
        let write_dir = |img: &mut Vec<u8>, d: &str, joliet: bool| {
            let ext = if joliet { &j_ext } else { &p_ext };
            let me = ext[d];
            let parent = if d.is_empty() {
                me
            } else {
                ext[&d[..d.rfind('/').unwrap_or(0)]]
            };
            let dsize = (dir_sectors * B) as u32;
            let rr = o.rr && !joliet;
            let mut recs = vec![
                record(
                    &[0],
                    me as u32,
                    dsize,
                    2,
                    &if rr {
                        rr_su(None, 0o40755, None, d.is_empty())
                    } else {
                        vec![]
                    },
                ),
                record(
                    &[1],
                    parent as u32,
                    dsize,
                    2,
                    &if rr {
                        rr_su(None, 0o40755, None, false)
                    } else {
                        vec![]
                    },
                ),
            ];
            for c in children(d) {
                let real = base(&c);
                let id = ids[&c];
                let name_for = |dir: bool| -> Vec<u8> {
                    if joliet {
                        let mut s: Vec<u8> =
                            real.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
                        if !dir {
                            s.extend_from_slice(&[0, b';', 0, b'1']);
                        }
                        s
                    } else if o.rr {
                        if dir {
                            format!("D{id}")
                        } else {
                            format!("F{id}.;1")
                        }
                        .into_bytes()
                    } else if dir {
                        real.to_uppercase().into_bytes()
                    } else {
                        format!("{};1", real.to_uppercase()).into_bytes()
                    }
                };
                match &tree[&c] {
                    Node::Dir => {
                        let su = if rr {
                            rr_su(Some(&real), 0o40755, None, false)
                        } else {
                            vec![]
                        };
                        recs.push(record(&name_for(true), ext[&c] as u32, dsize, 2, &su));
                    }
                    Node::File(_) => {
                        let parts = &data_ext[&c];
                        for (i, (at, len)) in parts.iter().enumerate() {
                            let flags = if i + 1 < parts.len() { 0x80 } else { 0 };
                            let su = if rr {
                                rr_su(Some(&real), 0o100644, None, false)
                            } else {
                                vec![]
                            };
                            recs.push(record(
                                &name_for(false),
                                *at as u32,
                                *len as u32,
                                flags,
                                &su,
                            ));
                        }
                    }
                    Node::Link(t) => {
                        let su = if rr {
                            rr_su(Some(&real), 0o120777, Some(t), false)
                        } else {
                            vec![]
                        };
                        recs.push(record(&name_for(false), 0, 0, 0, &su));
                    }
                }
            }
            let mut p = me * B;
            for r in recs {
                if (p % B) + r.len() > B {
                    p = (p / B + 1) * B;
                }
                assert!(
                    p + r.len() <= (me + dir_sectors) * B,
                    "test directory too big"
                );
                img[p..p + r.len()].copy_from_slice(&r);
                p += r.len();
            }
        };
        for d in &dirs {
            write_dir(&mut img, d, false);
            if o.joliet {
                write_dir(&mut img, d, true);
            }
        }
        for (at, d) in image_data {
            img[at * B..at * B + d.len()].copy_from_slice(&d);
        }
        let vd = |img: &mut Vec<u8>, sector: usize, ty: u8, root: usize, joliet: bool| {
            let v = &mut img[sector * B..(sector + 1) * B];
            v[0] = ty;
            v[1..6].copy_from_slice(b"CD001");
            v[6] = 1;
            if ty == 255 {
                return;
            }
            if joliet {
                v[88..91].copy_from_slice(b"%/E");
            }
            v[128..130].copy_from_slice(&(B as u16).to_le_bytes());
            let r = record(&[0], root as u32, (dir_sectors * B) as u32, 2, &[]);
            v[156..156 + 34].copy_from_slice(&r[..34]);
        };
        vd(&mut img, 16, 1, p_ext[""], false);
        if o.joliet {
            vd(&mut img, 17, 2, j_ext[""], true);
        }
        vd(&mut img, 18, 255, 0, false);
        std::fs::write(path, img).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::testimg::{make_iso_with, Opts};
    use super::*;
    use crate::archive::{read, ArchiveKind};
    use crate::ops::{ConflictAnswer, ConflictInfo, ErrorAnswer, OpObserver, Progress};

    struct Quiet;
    impl OpObserver for Quiet {
        fn progress(&self, _p: &Progress) {}
        fn conflict(&self, _c: &ConflictInfo) -> ConflictAnswer {
            ConflictAnswer::Skip
        }
        fn error(&self, _path: &str, _msg: &str) -> ErrorAnswer {
            ErrorAnswer::Skip
        }
        fn is_cancelled(&self) -> bool {
            false
        }
    }

    const ITEMS: &[(&str, Option<&[u8]>)] = &[
        ("Čitaj me.txt", Some(b"hello")),
        ("dir", None),
        ("dir/sub/data.bin", Some(&[7u8; 5000])),
    ];

    fn paths(v: &[IsoEntry]) -> Vec<&str> {
        let mut p: Vec<&str> = v.iter().map(|e| e.path.as_str()).collect();
        p.sort();
        p
    }

    fn image(o: Opts, links: &[(&str, &str)]) -> (tempfile::TempDir, std::path::PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.iso");
        make_iso_with(&p, ITEMS, o, links);
        (t, p)
    }

    #[test]
    fn rock_ridge_names_modes_links() {
        let o = Opts {
            rr: true,
            joliet: true,
            split: None,
        };
        let (_t, p) = image(o, &[("dir/ln", "../Čitaj me.txt")]);
        let v = walk(&p).unwrap();
        assert_eq!(
            paths(&v),
            [
                "dir",
                "dir/ln",
                "dir/sub",
                "dir/sub/data.bin",
                "Čitaj me.txt"
            ]
        );
        let f = v.iter().find(|e| e.path == "Čitaj me.txt").unwrap();
        assert_eq!(
            (f.size, f.mode, f.mtime),
            (5, Some(0o100644), 1_700_000_000)
        );
        let l = v.iter().find(|e| e.path == "dir/ln").unwrap();
        assert_eq!(l.link.as_deref(), Some("../Čitaj me.txt"));
    }

    #[test]
    fn joliet_names_without_rock_ridge() {
        let (_t, p) = image(
            Opts {
                rr: false,
                joliet: true,
                split: None,
            },
            &[],
        );
        let v = walk(&p).unwrap();
        assert_eq!(
            paths(&v),
            ["dir", "dir/sub", "dir/sub/data.bin", "Čitaj me.txt"]
        );
        assert!(v.iter().all(|e| e.mode.is_none()));
    }

    #[test]
    fn plain_names_lose_version() {
        let items: &[(&str, Option<&[u8]>)] = &[("readme.txt", Some(b"x")), ("docs/a", Some(b"y"))];
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("p.iso");
        make_iso_with(
            &p,
            items,
            Opts {
                rr: false,
                joliet: false,
                split: None,
            },
            &[],
        );
        assert_eq!(paths(&walk(&p).unwrap()), ["DOCS", "DOCS/A", "README.TXT"]);
    }

    #[test]
    fn multi_extent_file_is_one_entry() {
        let (_t, p) = image(
            Opts {
                rr: true,
                joliet: false,
                split: Some(2048),
            },
            &[],
        );
        let v = walk(&p).unwrap();
        let d = v.iter().find(|e| e.path == "dir/sub/data.bin").unwrap();
        assert_eq!((d.size, d.extents.len()), (5000, 3));
        let out = tempfile::tempdir().unwrap();
        let n = read::extract(
            &p,
            ArchiveKind::Iso,
            &["dir".into()],
            out.path(),
            None,
            &Quiet,
        )
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(
            std::fs::read(out.path().join("dir/sub/data.bin")).unwrap(),
            vec![7u8; 5000]
        );
    }

    #[test]
    fn extract_all_with_link() {
        let o = Opts {
            rr: true,
            joliet: true,
            split: None,
        };
        let (_t, p) = image(o, &[("dir/ln", "../Čitaj me.txt")]);
        let out = tempfile::tempdir().unwrap();
        let n =
            read::extract(&p, ArchiveKind::Iso, &["".into()], out.path(), None, &Quiet).unwrap();
        assert_eq!(n, 3);
        assert_eq!(
            std::fs::read(out.path().join("Čitaj me.txt")).unwrap(),
            b"hello"
        );
        let ln = out.path().join("dir/ln");
        assert_eq!(
            std::fs::read_link(&ln).unwrap().to_str(),
            Some("../Čitaj me.txt")
        );
    }

    #[test]
    fn index_and_listing() {
        let (_t, p) = image(
            Opts {
                rr: true,
                joliet: true,
                split: None,
            },
            &[],
        );
        let idx = read::read_index(&p, ArchiveKind::Iso).unwrap();
        let list = crate::archive::list_inner(&idx, "dir").unwrap();
        assert_eq!(
            list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["sub"]
        );
    }

    #[test]
    fn writes_are_refused() {
        let (_t, p) = image(
            Opts {
                rr: true,
                joliet: false,
                split: None,
            },
            &[],
        );
        let cache = crate::archive::IndexCache::new();
        let r = crate::archive::write::rewrite(&p, ArchiveKind::Iso, &[], &cache, &Quiet);
        assert!(matches!(r, Err(ArchiveError::Unsupported(_))), "{r:?}");
    }

    #[test]
    fn damaged_images_fail_cleanly() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("x.iso");
        std::fs::write(&p, b"not an iso at all").unwrap();
        assert!(matches!(walk(&p), Err(ArchiveError::Corrupt(_))));
        // Truncated: the directories are gone.
        let (_t2, good) = image(
            Opts {
                rr: true,
                joliet: true,
                split: None,
            },
            &[],
        );
        let bytes = std::fs::read(&good).unwrap();
        std::fs::write(&p, &bytes[..19 * 2048]).unwrap();
        assert!(walk(&p).is_err());
        // Garbage after valid descriptors must never panic or hang.
        let mut seed = 0x2545_f491_u32;
        for _ in 0..200 {
            let mut b = bytes.clone();
            for _ in 0..64 {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let at = 19 * 2048 + (seed as usize % (b.len() - 19 * 2048));
                b[at] = (seed >> 8) as u8;
            }
            std::fs::write(&p, &b).unwrap();
            let _ = walk(&p);
        }
    }

    #[test]
    fn directory_loop_terminates() {
        let (_t, p) = image(
            Opts {
                rr: false,
                joliet: false,
                split: None,
            },
            &[],
        );
        let mut b = std::fs::read(&p).unwrap();
        // Point "DIR" (in the root at sector 19) back at the root itself.
        let root = &b[19 * 2048..20 * 2048];
        let at = root.windows(3).position(|w| w == b"DIR").unwrap() + 19 * 2048 - 33;
        b[at + 2..at + 6].copy_from_slice(&19u32.to_le_bytes());
        std::fs::write(&p, &b).unwrap();
        assert!(walk(&p).is_ok());
    }

    #[test]
    fn dates() {
        assert_eq!(short_date(&[123, 11, 14, 22, 13, 20, 0]), 1_700_000_000);
        // Same instant written at UTC+1 (4 quarters).
        assert_eq!(short_date(&[123, 11, 14, 23, 13, 20, 4]), 1_700_000_000);
        assert_eq!(long_date(b"2023111422132000\0"), 1_700_000_000);
        assert_eq!(short_date(&[0; 7]), 0);
    }
}
