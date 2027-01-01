//! Archives as folders: location parsing, index and listing.

pub(crate) mod iso;
pub mod pack;
pub mod read;
#[cfg(test)]
pub(crate) mod testutil;
mod udf;
pub mod write;
pub(crate) mod ziptime;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::ser::SerializeStruct;
use serde::Serialize;
use thiserror::Error;
use unicode_normalization::UnicodeNormalization;

use crate::listing::{sort_entries, Entry, ListError};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ArchiveKind {
    Zip,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    Gz,
    /// One bzip2-compressed file.
    Bz2,
    /// One xz-compressed file.
    Xz,
    /// One Zstandard-compressed file.
    Zst,
    SevenZ,
    /// ISO 9660 disc image, read-only.
    Iso,
    /// RAR archive, read-only.
    Rar,
    /// Microsoft cabinet (.cab), read-only.
    Cab,
}

impl ArchiveKind {
    /// Recognizes a supported archive by file name, case-insensitively.
    pub fn from_name(name: &str) -> Option<ArchiveKind> {
        let n = name.to_lowercase();
        let ends = |s: &[&str]| s.iter().any(|x| n.ends_with(x));
        if ends(&[".tar.gz", ".tgz"]) {
            Some(ArchiveKind::TarGz)
        } else if ends(&[".tar.bz2", ".tbz2", ".tbz", ".tb2"]) {
            Some(ArchiveKind::TarBz2)
        } else if ends(&[".tar.xz", ".txz"]) {
            Some(ArchiveKind::TarXz)
        } else if ends(&[".tar.zst", ".tzst"]) {
            Some(ArchiveKind::TarZst)
        } else if ends(&[".gz"]) {
            Some(ArchiveKind::Gz)
        } else if ends(&[".bz2"]) {
            Some(ArchiveKind::Bz2)
        } else if ends(&[".xz"]) {
            Some(ArchiveKind::Xz)
        } else if ends(&[".zst"]) {
            Some(ArchiveKind::Zst)
        } else if ends(&[".tar"]) {
            Some(ArchiveKind::Tar)
        } else if ends(ZIP_SUFFIXES) {
            Some(ArchiveKind::Zip)
        } else if ends(&[".7z"]) {
            Some(ArchiveKind::SevenZ)
        } else if ends(&[".iso"]) {
            Some(ArchiveKind::Iso)
        } else if ends(&[".rar"]) {
            Some(ArchiveKind::Rar)
        } else if ends(&[".cab"]) {
            Some(ArchiveKind::Cab)
        } else {
            None
        }
    }
}

/// Names opened as zip archives: zip itself and the package formats that are plain zip files.
/// Office documents and e-books (also zip inside) open with their app; Ctrl+PgDn enters them.
pub const ZIP_SUFFIXES: &[&str] = &[
    ".zip", ".jar", ".war", ".ear", ".apk", ".aab", ".ipa", ".xpi", ".whl", ".nupkg", ".vsix",
    ".cbz",
];

impl ArchiveKind {
    /// A tar archive, plain or compressed as a whole.
    pub fn is_tar(self) -> bool {
        matches!(
            self,
            ArchiveKind::Tar
                | ArchiveKind::TarGz
                | ArchiveKind::TarBz2
                | ArchiveKind::TarXz
                | ArchiveKind::TarZst
        )
    }

    /// One compressed file (gz, bz2, xz, zst): the archive holds exactly one entry.
    pub fn is_single(self) -> bool {
        matches!(
            self,
            ArchiveKind::Gz | ArchiveKind::Bz2 | ArchiveKind::Xz | ArchiveKind::Zst
        )
    }

    /// Compressed as one stream: reading anything means decompressing from the start.
    pub fn is_stream_compressed(self) -> bool {
        matches!(
            self,
            ArchiveKind::TarGz | ArchiveKind::TarBz2 | ArchiveKind::TarXz | ArchiveKind::TarZst
        ) || self.is_single()
    }
}

/// The tar stream of a tar archive of `kind` read from `r` (decompressed as needed).
pub(crate) fn tar_decoder<'a, R: std::io::Read + 'a>(
    kind: ArchiveKind,
    r: R,
) -> Box<dyn std::io::Read + 'a> {
    match kind {
        ArchiveKind::TarGz | ArchiveKind::Gz => Box::new(flate2::read::MultiGzDecoder::new(r)),
        ArchiveKind::TarBz2 | ArchiveKind::Bz2 => Box::new(bzip2::read::MultiBzDecoder::new(r)),
        ArchiveKind::TarXz | ArchiveKind::Xz => Box::new(lzma_rust2::XzReader::new(r, true)),
        ArchiveKind::TarZst | ArchiveKind::Zst => match zstd::stream::read::Decoder::new(r) {
            Ok(d) => Box::new(d),
            Err(e) => Box::new(FailingReader(Some(e))),
        },
        _ => Box::new(r),
    }
}

/// A reader whose first read fails with the error a decoder gave when it was created.
struct FailingReader(Option<std::io::Error>);

impl std::io::Read for FailingReader {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(self
            .0
            .take()
            .unwrap_or_else(|| std::io::Error::other("decoder failed")))
    }
}

/// A compressing writer for a tar archive of `kind` (or for the one file of a bz2, xz or zst
/// file); `finish` ends the stream.
pub(crate) enum TarSink<W: std::io::Write> {
    Plain(W),
    Gz(flate2::write::GzEncoder<W>),
    Bz2(bzip2::write::BzEncoder<W>),
    Xz(lzma_rust2::XzWriter<W>),
    Zst(zstd::stream::write::Encoder<'static, W>),
}

impl<W: std::io::Write> TarSink<W> {
    pub(crate) fn new(kind: ArchiveKind, w: W) -> std::io::Result<Self> {
        Ok(match kind {
            ArchiveKind::TarGz | ArchiveKind::Gz => TarSink::Gz(flate2::write::GzEncoder::new(
                w,
                flate2::Compression::default(),
            )),
            ArchiveKind::TarBz2 | ArchiveKind::Bz2 => TarSink::Bz2(bzip2::write::BzEncoder::new(
                w,
                bzip2::Compression::default(),
            )),
            ArchiveKind::TarXz | ArchiveKind::Xz => TarSink::Xz(
                lzma_rust2::XzWriter::new(w, lzma_rust2::XzOptions::with_preset(6))
                    .map_err(std::io::Error::other)?,
            ),
            ArchiveKind::TarZst | ArchiveKind::Zst => {
                let mut e = zstd::stream::write::Encoder::new(w, 3)?;
                // The size is not known up front; a checksum lets a damaged copy be noticed.
                e.include_checksum(true)?;
                TarSink::Zst(e)
            }
            _ => TarSink::Plain(w),
        })
    }

    pub(crate) fn finish(self) -> std::io::Result<W> {
        match self {
            TarSink::Plain(w) => Ok(w),
            TarSink::Gz(e) => e.finish(),
            TarSink::Bz2(e) => e.finish(),
            TarSink::Xz(e) => e.finish().map_err(std::io::Error::other),
            TarSink::Zst(e) => e.finish(),
        }
    }
}

impl<W: std::io::Write> std::io::Write for TarSink<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            TarSink::Plain(w) => w.write(buf),
            TarSink::Gz(e) => e.write(buf),
            TarSink::Bz2(e) => e.write(buf),
            TarSink::Xz(e) => e.write(buf).map_err(std::io::Error::other),
            TarSink::Zst(e) => e.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            TarSink::Plain(w) => w.flush(),
            TarSink::Gz(e) => e.flush(),
            TarSink::Bz2(e) => e.flush(),
            TarSink::Xz(e) => e.flush().map_err(std::io::Error::other),
            TarSink::Zst(e) => e.flush(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArchiveLoc {
    /// The archive file that is read and written.
    pub archive: PathBuf,
    pub kind: ArchiveKind,
    /// Path inside the archive without leading or trailing `/`; the root is `""`.
    pub inner: String,
    /// The archive as the user sees it: `archive` itself, or for an archive inside another
    /// one its path through the outer archive (`archive` is then a temp copy, see
    /// `vfs::resolve`).
    pub shown: PathBuf,
}

impl ArchiveLoc {
    /// True for an archive inside another archive.
    pub fn is_nested(&self) -> bool {
        self.archive != self.shown
    }
}

/// True for a regular file, or a symlink that points to one.
fn is_regular_file(p: &Path) -> bool {
    match std::fs::symlink_metadata(p) {
        Ok(md) if md.file_type().is_symlink() => std::fs::metadata(p).is_ok_and(|m| m.is_file()),
        Ok(md) => md.is_file(),
        Err(_) => false,
    }
}

/// Files opened as archives by their content (Ctrl+PgDn on an unknown extension), for this
/// run of the program.
static BY_CONTENT: Mutex<Option<HashMap<PathBuf, ArchiveKind>>> = Mutex::new(None);

pub(crate) fn opened_by_content(path: &Path) -> Option<ArchiveKind> {
    let map = BY_CONTENT.lock().unwrap_or_else(|e| e.into_inner());
    map.as_ref()?.get(path).copied()
}

/// Recognizes the archive in `path` by its content and, when it is one, lets its location be
/// entered like an archive with a known extension. `Ok(None)`: not a supported archive.
pub fn open_by_content(path: &Path) -> Result<Option<ArchiveKind>, ArchiveError> {
    open_by_content_as(path, path)
}

/// `open_by_content` of the file `file`, entered as `shown` (an archive entry's temp copy is
/// registered under the entry's location).
pub(crate) fn open_by_content_as(
    file: &Path,
    shown: &Path,
) -> Result<Option<ArchiveKind>, ArchiveError> {
    let kind = sniff(file)?;
    if let Some(k) = kind {
        let mut map = BY_CONTENT.lock().unwrap_or_else(|e| e.into_inner());
        map.get_or_insert_with(HashMap::new)
            .insert(shown.to_path_buf(), k);
    }
    Ok(kind)
}

/// The archive kind by the first bytes of the file (and its end, for zip files with a prefix
/// such as self-extracting ones).
pub fn sniff(path: &Path) -> Result<Option<ArchiveKind>, ArchiveError> {
    sniff_with(path, true)
}

/// `deep`: also the ISO volume descriptor at 32 KiB and a zip end record near the end. Those
/// are guesses (a tar holding a zip as its last member ends in one), good enough for
/// Ctrl+PgDn but never to overrule a file's name.
fn sniff_with(path: &Path, deep: bool) -> Result<Option<ArchiveKind>, ArchiveError> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| read::io_err(&e, path))?;
    let len = f.metadata().map_err(|e| read::io_err(&e, path))?.len();
    let mut head = vec![0u8; 512];
    let n = read_up_to(&mut f, &mut head).map_err(|e| read::io_err(&e, path))?;
    head.truncate(n);
    let starts = |m: &[u8]| head.starts_with(m);
    let is_tar = |h: &[u8]| h.len() >= 262 && &h[257..262] == b"ustar";
    // The start of what a compressed stream holds.
    let inner = |r: &mut dyn Read| -> Vec<u8> {
        let mut b = vec![0u8; 512];
        let n = read_up_to(r, &mut b).unwrap_or(0);
        b.truncate(n);
        b
    };
    if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") || starts(b"PK\x07\x08") {
        return Ok(Some(ArchiveKind::Zip));
    }
    if starts(b"7z\xBC\xAF\x27\x1C") {
        return Ok(Some(ArchiveKind::SevenZ));
    }
    if starts(b"Rar!\x1A\x07") {
        return Ok(Some(ArchiveKind::Rar));
    }
    if starts(b"MSCF\0\0\0\0") {
        return Ok(Some(ArchiveKind::Cab));
    }
    if is_tar(&head) {
        return Ok(Some(ArchiveKind::Tar));
    }
    let reopen = || std::fs::File::open(path).map(std::io::BufReader::new);
    if starts(&[0x1F, 0x8B]) {
        let f = reopen().map_err(|e| read::io_err(&e, path))?;
        let b = inner(&mut flate2::read::GzDecoder::new(f));
        return Ok(Some(if is_tar(&b) {
            ArchiveKind::TarGz
        } else {
            ArchiveKind::Gz
        }));
    }
    // A compressed stream: a tar inside, or one compressed file.
    for (magic, tar, single) in [
        (&b"BZh"[..], ArchiveKind::TarBz2, ArchiveKind::Bz2),
        (
            &[0xFD, b'7', b'z', b'X', b'Z', 0][..],
            ArchiveKind::TarXz,
            ArchiveKind::Xz,
        ),
        (
            &[0x28, 0xB5, 0x2F, 0xFD][..],
            ArchiveKind::TarZst,
            ArchiveKind::Zst,
        ),
    ] {
        if starts(magic) {
            let f = reopen().map_err(|e| read::io_err(&e, path))?;
            let b = inner(&mut *tar_decoder(tar, f));
            return Ok(Some(if is_tar(&b) { tar } else { single }));
        }
    }
    if !deep {
        return Ok(None);
    }
    if len >= 16 * 2048 + 6 {
        let mut vd = [0u8; 6];
        f.seek(SeekFrom::Start(16 * 2048))
            .and_then(|_| f.read_exact(&mut vd))
            .map_err(|e| read::io_err(&e, path))?;
        if &vd[1..6] == b"CD001" {
            return Ok(Some(ArchiveKind::Iso));
        }
        // A UDF-only image: BEA01, then NSR02/NSR03 in the next descriptors.
        let mut vrs = [0u8; 3 * 2048];
        if len >= 19 * 2048 && f.read_exact(&mut vrs[6..]).is_ok() {
            vrs[..6].copy_from_slice(&vd);
            let id = |k: usize| &vrs[k * 2048 + 1..k * 2048 + 6];
            if id(0) == b"BEA01" && (1..3).any(|k| id(k) == b"NSR02" || id(k) == b"NSR03") {
                return Ok(Some(ArchiveKind::Iso));
            }
        }
    }
    // A zip with something in front (self-extracting .exe): its end record is near the end.
    let tail_len = len.min(66 * 1024);
    let mut tail = vec![0u8; tail_len as usize];
    f.seek(SeekFrom::Start(len - tail_len))
        .and_then(|_| f.read_exact(&mut tail))
        .map_err(|e| read::io_err(&e, path))?;
    if tail.windows(4).any(|w| w == b"PK\x05\x06") {
        return Ok(Some(ArchiveKind::Zip));
    }
    Ok(None)
}

fn read_up_to(r: &mut dyn std::io::Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

impl ArchiveKind {
    /// The compression around the content (or the container format itself): kinds with the
    /// same layer read the same first bytes.
    fn layer(self) -> u8 {
        match self {
            ArchiveKind::Tar => 0,
            ArchiveKind::TarGz | ArchiveKind::Gz => 1,
            ArchiveKind::TarBz2 | ArchiveKind::Bz2 => 2,
            ArchiveKind::TarXz | ArchiveKind::Xz => 3,
            ArchiveKind::TarZst | ArchiveKind::Zst => 4,
            ArchiveKind::Zip => 5,
            ArchiveKind::SevenZ => 6,
            ArchiveKind::Iso => 7,
            ArchiveKind::Rar => 8,
            ArchiveKind::Cab => 9,
        }
    }

    /// Why this kind cannot be changed, for kinds fxfm only reads.
    pub fn read_only(self) -> Option<&'static str> {
        match self {
            ArchiveKind::Iso => Some("ISO images are read-only"),
            ArchiveKind::Rar => Some("RAR archives are read-only"),
            ArchiveKind::Cab => Some("CAB archives are read-only"),
            _ => None,
        }
    }
}

/// What the content of each archive file was found to be, with the size and time it had.
type ContentCache = HashMap<PathBuf, (u64, Option<std::time::SystemTime>, Option<ArchiveKind>)>;
static CONTENT_KINDS: Mutex<Option<ContentCache>> = Mutex::new(None);

/// The kind of the archive file `path` whose name says `by_name`: the content's kind when
/// the file starts with another format's header (a gzipped tar named `.tar`, a 7z named
/// `.zip`), as TC does. Anything else keeps the name's kind, and a cloud placeholder is never
/// read (that would download it).
pub(crate) fn checked_kind(path: &Path, by_name: ArchiveKind) -> ArchiveKind {
    let Ok(md) = std::fs::metadata(path) else {
        return by_name;
    };
    if crate::search::scan::is_dataless(&md) {
        return by_name;
    }
    let stamp = (md.len(), md.modified().ok());
    let found = {
        let map = CONTENT_KINDS.lock().unwrap_or_else(|e| e.into_inner());
        map.as_ref()
            .and_then(|m| m.get(path))
            .filter(|c| (c.0, c.1) == stamp)
            .map(|c| c.2)
    };
    let content = found.unwrap_or_else(|| {
        let k = sniff_with(path, false).ok().flatten();
        let mut map = CONTENT_KINDS.lock().unwrap_or_else(|e| e.into_inner());
        map.get_or_insert_with(HashMap::new)
            .insert(path.to_path_buf(), (stamp.0, stamp.1, k));
        k
    });
    match content {
        Some(k) if k.layer() != by_name.layer() => k,
        _ => by_name,
    }
}

/// Splits `loc` into archive file and inner path. The first component that is an existing
/// regular file with a supported archive name (or one opened by content) is the archive.
pub fn split_location(loc: &str) -> Option<ArchiveLoc> {
    use std::path::Component;
    let comps: Vec<Component> = Path::new(loc).components().collect();
    let mut cur = PathBuf::new();
    for (i, c) in comps.iter().enumerate() {
        cur.push(c.as_os_str());
        let Component::Normal(name) = c else { continue };
        let Some(kind) =
            opened_by_content(&cur).or_else(|| ArchiveKind::from_name(&name.to_string_lossy()))
        else {
            continue;
        };
        if is_regular_file(&cur) {
            let kind = checked_kind(&cur, kind);
            let inner = comps[i + 1..]
                .iter()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            return Some(ArchiveLoc {
                shown: cur.clone(),
                archive: cur,
                kind,
                inner,
            });
        }
    }
    None
}

#[derive(Error, Debug, Clone, PartialEq)]
pub enum ArchiveError {
    #[error("password required")]
    PasswordRequired,
    #[error("wrong password")]
    WrongPassword,
    #[error("{0}")]
    Unsupported(String),
    #[error("not found in archive: {0}")]
    NotFound(String),
    #[error("already exists in archive: {0}")]
    Exists(String),
    #[error("corrupt archive: {0}")]
    Corrupt(String),
    #[error("{0}")]
    Io(String),
    #[error("operation cancelled")]
    Cancelled,
}

impl Serialize for ArchiveError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let kind = match self {
            ArchiveError::PasswordRequired => "passwordRequired",
            ArchiveError::WrongPassword => "wrongPassword",
            ArchiveError::Unsupported(_) => "unsupported",
            ArchiveError::NotFound(_) => "notFound",
            ArchiveError::Exists(_) => "exists",
            ArchiveError::Corrupt(_) => "corrupt",
            ArchiveError::Io(_) => "io",
            ArchiveError::Cancelled => "cancelled",
        };
        let mut st = s.serialize_struct("ArchiveError", 2)?;
        st.serialize_field("kind", kind)?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}

pub(crate) const S_IFDIR: u32 = 0o040000;
pub(crate) const S_IFREG: u32 = 0o100000;
pub(crate) const S_IFLNK: u32 = 0o120000;

#[derive(Clone, Debug, PartialEq)]
pub struct IndexEntry {
    /// NFC, no leading or trailing `/`.
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    /// Unix seconds.
    pub mtime: i64,
    /// Includes the file type bits, like `st_mode`.
    pub mode: u32,
    pub encrypted: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct ArchiveIndex {
    /// Sorted by `path`, including synthesized directories.
    pub entries: Vec<IndexEntry>,
}

/// Outcome of checking a raw archive entry name.
pub(crate) enum NameCheck {
    /// Safe: NFC, no leading or trailing `/`.
    Ok(String),
    /// Nothing to extract (empty or only `.` components).
    Empty,
    /// Absolute, drive-letter or `..` name that must not be exposed.
    Unsafe,
}

pub(crate) fn check_name(raw: &str) -> NameCheck {
    let bytes = raw.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if raw.starts_with('/') || drive {
        log::warn!("skipping archive entry with absolute path: {raw:?}");
        return NameCheck::Unsafe;
    }
    let mut parts = Vec::new();
    for c in raw.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                log::warn!("skipping archive entry with '..': {raw:?}");
                return NameCheck::Unsafe;
            }
            _ => parts.push(c),
        }
    }
    if parts.is_empty() {
        return NameCheck::Empty;
    }
    NameCheck::Ok(parts.join("/").nfc().collect())
}

/// Normalizes an archive entry name to NFC with no leading or trailing `/`. Returns `None`
/// (with a warning for unsafe names) for names that must not be exposed.
pub(crate) fn normalize_name(raw: &str) -> Option<String> {
    match check_name(raw) {
        NameCheck::Ok(n) => Some(n),
        _ => None,
    }
}

impl ArchiveIndex {
    /// Builds the index from raw entries: the last duplicate wins, directories that only
    /// appear as a prefix are synthesized, the result is sorted by path.
    pub fn build(raw: Vec<IndexEntry>) -> ArchiveIndex {
        let mut by_path: HashMap<String, IndexEntry> = HashMap::with_capacity(raw.len());
        for e in raw {
            by_path.insert(e.path.clone(), e);
        }
        let mut synth: HashMap<&str, i64> = HashMap::new();
        for e in by_path.values() {
            for (i, _) in e.path.match_indices('/') {
                let anc = &e.path[..i];
                if !by_path.contains_key(anc) {
                    let m = synth.entry(anc).or_insert(e.mtime);
                    *m = (*m).max(e.mtime);
                }
            }
        }
        let synth: Vec<IndexEntry> = synth
            .into_iter()
            .map(|(p, mtime)| IndexEntry {
                path: p.to_string(),
                is_dir: true,
                is_symlink: false,
                size: 0,
                mtime,
                mode: S_IFDIR | 0o755,
                encrypted: false,
            })
            .collect();
        let mut entries: Vec<IndexEntry> = by_path.into_values().chain(synth).collect();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        ArchiveIndex { entries }
    }

    pub(crate) fn find(&self, path: &str) -> Option<&IndexEntry> {
        self.entries
            .binary_search_by(|e| e.path.as_str().cmp(path))
            .ok()
            .map(|i| &self.entries[i])
    }
}

const CACHE_MAX: usize = 8;

struct Slot {
    size: u64,
    mtime_ns: i64,
    index: Arc<ArchiveIndex>,
    used: u64,
}

#[derive(Default)]
struct CacheState {
    map: HashMap<PathBuf, Slot>,
    tick: u64,
}

/// Parsed archive indexes keyed by file, valid while size and mtime stay the same.
/// Keeps at most 8 archives, evicting the least recently used.
#[derive(Default)]
pub struct IndexCache {
    state: Mutex<CacheState>,
}

pub(crate) fn stat_key(path: &Path) -> Result<(u64, i64), ArchiveError> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(path).map_err(|e| read::io_err(&e, path))?;
    Ok((md.len(), md.mtime() * 1_000_000_000 + md.mtime_nsec()))
}

impl IndexCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, path: &Path, kind: ArchiveKind) -> Result<Arc<ArchiveIndex>, ArchiveError> {
        let (size, mtime_ns) = stat_key(path)?;
        {
            let mut st = self.state.lock().unwrap();
            st.tick += 1;
            let tick = st.tick;
            if let Some(slot) = st.map.get_mut(path) {
                if slot.size == size && slot.mtime_ns == mtime_ns {
                    slot.used = tick;
                    return Ok(slot.index.clone());
                }
            }
        }
        let index = Arc::new(read::read_index(path, kind)?);
        let mut st = self.state.lock().unwrap();
        st.tick += 1;
        let used = st.tick;
        st.map.insert(
            path.to_path_buf(),
            Slot {
                size,
                mtime_ns,
                index: index.clone(),
                used,
            },
        );
        while st.map.len() > CACHE_MAX {
            let oldest = st
                .map
                .iter()
                .min_by_key(|(_, s)| s.used)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => st.map.remove(&k),
                None => break,
            };
        }
        Ok(index)
    }

    pub fn invalidate(&self, path: &Path) {
        self.state.lock().unwrap().map.remove(path);
    }
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.') || name == "__MACOSX"
}

/// Lists the direct children of `inner` (`""` is the archive root), sorted with `sort_entries`.
pub fn list_inner(index: &ArchiveIndex, inner: &str) -> Result<Vec<Entry>, ListError> {
    let range: &[IndexEntry] = if inner.is_empty() {
        &index.entries
    } else {
        match index.find(inner) {
            None => return Err(ListError::NotFound(inner.to_string())),
            Some(e) if !e.is_dir => return Err(ListError::NotADirectory(inner.to_string())),
            Some(_) => {}
        }
        let prefix = format!("{inner}/");
        let lo = index
            .entries
            .partition_point(|e| e.path.as_str() < prefix.as_str());
        let hi = lo
            + index.entries[lo..]
                .iter()
                .take_while(|e| e.path.starts_with(&prefix))
                .count();
        &index.entries[lo..hi]
    };
    let skip = if inner.is_empty() { 0 } else { inner.len() + 1 };
    let mut out: Vec<Entry> = range
        .iter()
        .filter_map(|e| {
            let name = &e.path[skip..];
            if name.contains('/') {
                return None;
            }
            Some(Entry {
                hidden: is_hidden(name),
                name: name.to_string(),
                is_dir: e.is_dir,
                is_symlink: e.is_symlink,
                size: e.size,
                mtime: e.mtime,
                mode: e.mode,
            })
        })
        .collect();
    sort_entries(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn sniff_recognizes_content_under_any_name() {
        use super::testutil::build;
        let t = tempfile::tempdir().unwrap();
        let items: &[super::testutil::Item] = &[("d", None), ("d/a.txt", Some(b"alpha"))];
        for kind in [
            ArchiveKind::Zip,
            ArchiveKind::Tar,
            ArchiveKind::TarGz,
            ArchiveKind::TarBz2,
            ArchiveKind::TarXz,
            ArchiveKind::TarZst,
            ArchiveKind::SevenZ,
            ArchiveKind::Iso,
            ArchiveKind::Cab,
        ] {
            let p = t.path().join(format!("{kind:?}.xyz"));
            build(kind, &p, items);
            assert_eq!(sniff(&p).unwrap(), Some(kind), "{kind:?}");
        }
        let gz = t.path().join("plain.dat");
        super::testutil::make_gz(&gz, Some("a.txt"), b"x");
        assert_eq!(sniff(&gz).unwrap(), Some(ArchiveKind::Gz));
        for kind in [ArchiveKind::Bz2, ArchiveKind::Xz, ArchiveKind::Zst] {
            let p = t.path().join(format!("one-{kind:?}.dat"));
            build(kind, &p, &[("x", Some(b"just one file"))]);
            assert_eq!(sniff(&p).unwrap(), Some(kind), "{kind:?}");
        }
        let txt = t.path().join("notes.xyz");
        std::fs::write(&txt, b"just text").unwrap();
        assert_eq!(sniff(&txt).unwrap(), None);
        let empty = t.path().join("empty.xyz");
        std::fs::write(&empty, b"").unwrap();
        assert_eq!(sniff(&empty).unwrap(), None);
        let rar = t.path().join("r.xyz");
        std::fs::write(&rar, b"Rar!\x1a\x07\x01\x00rest").unwrap();
        assert_eq!(sniff(&rar).unwrap(), Some(ArchiveKind::Rar));
    }

    #[test]
    fn zip_with_prefix_opens_by_content() {
        let t = tempfile::tempdir().unwrap();
        let z = t.path().join("a.zip");
        super::testutil::make_zip(&z, &[("a.txt", Some(b"alpha"))]);
        let mut sfx = vec![0x4D, 0x5A];
        sfx.extend(std::iter::repeat_n(0u8, 5000));
        sfx.extend(std::fs::read(&z).unwrap());
        let p = t.path().join("setup.exe");
        std::fs::write(&p, sfx).unwrap();
        assert_eq!(sniff(&p).unwrap(), Some(ArchiveKind::Zip));
        let idx = read::read_index(&p, ArchiveKind::Zip).unwrap();
        assert_eq!(idx.entries.len(), 1);
    }

    #[test]
    fn misnamed_archive_opens_as_its_content() {
        let t = tempfile::tempdir().unwrap();
        let items: &[super::testutil::Item] = &[("d", None), ("d/a.txt", Some(b"alpha"))];
        for (name, real) in [
            ("backup.tar", ArchiveKind::TarGz),
            ("backup2.tar", ArchiveKind::TarXz),
            ("plain.tar.gz", ArchiveKind::Tar),
            ("seven.zip", ArchiveKind::SevenZ),
        ] {
            let p = t.path().join(name);
            build(real, &p, items);
            let l = split_location(&format!("{}/d", p.display())).unwrap();
            assert_eq!(l.kind, real, "{name}");
            assert_eq!(names(&list(&p, l.kind, "d")), ["a.txt"], "{name}");
        }
        // Same compression as the name says: the name decides (a .gz holding a tar stays a .gz).
        let p = t.path().join("one.gz");
        build(ArchiveKind::TarGz, &p, items);
        assert_eq!(
            split_location(&p.display().to_string()).unwrap().kind,
            ArchiveKind::Gz
        );
        // Content fxfm does not know keeps the name's kind (and fails as before when read).
        let p = t.path().join("junk.tar");
        std::fs::write(&p, b"not an archive at all").unwrap();
        assert_eq!(
            split_location(&p.display().to_string()).unwrap().kind,
            ArchiveKind::Tar
        );
        // A zip end record near the end is no header: a tar ending in a zip stays a tar.
        let p = t.path().join("ends-in-zip.tar");
        let zip = t.path().join("inner.zip");
        build(ArchiveKind::Zip, &zip, items);
        let mut bytes = vec![0u8; 1024];
        bytes.extend(std::fs::read(&zip).unwrap());
        std::fs::write(&p, bytes).unwrap();
        assert_eq!(sniff(&p).unwrap(), Some(ArchiveKind::Zip));
        assert_eq!(
            split_location(&p.display().to_string()).unwrap().kind,
            ArchiveKind::Tar
        );
        // Rewritten with another format: the new content counts.
        let p = t.path().join("swap.tar");
        build(ArchiveKind::Tar, &p, items);
        assert_eq!(
            split_location(&p.display().to_string()).unwrap().kind,
            ArchiveKind::Tar
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
        build(ArchiveKind::TarBz2, &p, items);
        assert_eq!(
            split_location(&p.display().to_string()).unwrap().kind,
            ArchiveKind::TarBz2
        );
    }

    #[test]
    fn opened_by_content_is_a_location() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("pero.xzy");
        super::testutil::make_zip(&p, &[("d/a.txt", Some(b"alpha"))]);
        let loc = format!("{}/d", p.display());
        assert_eq!(split_location(&loc), None);
        assert_eq!(open_by_content(&p).unwrap(), Some(ArchiveKind::Zip));
        let l = split_location(&loc).unwrap();
        assert_eq!(
            (l.archive, l.kind, l.inner.as_str()),
            (p, ArchiveKind::Zip, "d")
        );
    }

    use super::testutil::*;
    use super::*;

    fn names(v: &[Entry]) -> Vec<&str> {
        v.iter().map(|e| e.name.as_str()).collect()
    }

    fn list(path: &Path, kind: ArchiveKind, inner: &str) -> Vec<Entry> {
        let idx = read::read_index(path, kind).unwrap();
        list_inner(&idx, inner).unwrap()
    }

    #[test]
    fn kind_from_name() {
        use ArchiveKind::*;
        assert_eq!(ArchiveKind::from_name("a.ZIP"), Some(Zip));
        assert_eq!(ArchiveKind::from_name("x.tar.gz"), Some(TarGz));
        assert_eq!(ArchiveKind::from_name("x.tgz"), Some(TarGz));
        assert_eq!(ArchiveKind::from_name("x.tar"), Some(Tar));
        assert_eq!(ArchiveKind::from_name("x.gz"), Some(Gz));
        assert_eq!(ArchiveKind::from_name("x.7z"), Some(SevenZ));
        assert_eq!(ArchiveKind::from_name("x.rar"), Some(ArchiveKind::Rar));
        assert_eq!(ArchiveKind::from_name("i640.CAB"), Some(ArchiveKind::Cab));
        assert_eq!(ArchiveKind::from_name("x.bz2"), Some(Bz2));
        assert_eq!(ArchiveKind::from_name("x.tar.bz2"), Some(TarBz2));
        assert_eq!(ArchiveKind::from_name("x.TBZ2"), Some(TarBz2));
        assert_eq!(ArchiveKind::from_name("x.tbz"), Some(TarBz2));
        assert_eq!(ArchiveKind::from_name("x.tar.xz"), Some(TarXz));
        assert_eq!(ArchiveKind::from_name("x.txz"), Some(TarXz));
        assert_eq!(ArchiveKind::from_name("x.tar.zst"), Some(TarZst));
        assert_eq!(ArchiveKind::from_name("x.TZST"), Some(TarZst));
        assert_eq!(ArchiveKind::from_name("x.tb2"), Some(TarBz2));
        assert_eq!(ArchiveKind::from_name("dump.sql.bz2"), Some(Bz2));
        assert_eq!(ArchiveKind::from_name("log.xz"), Some(Xz));
        assert_eq!(ArchiveKind::from_name("data.zst"), Some(Zst));
        for zip in [
            "a.jar", "b.WAR", "c.apk", "d.whl", "e.nupkg", "f.cbz", "g.ipa",
        ] {
            assert_eq!(ArchiveKind::from_name(zip), Some(Zip), "{zip}");
        }
        // Documents that are zip files inside still open with their app.
        assert_eq!(ArchiveKind::from_name("report.docx"), None);
        assert_eq!(ArchiveKind::from_name("book.epub"), None);
        assert_eq!(ArchiveKind::from_name("x.xz"), Some(Xz));
    }

    #[test]
    fn split_location_finds_archive_and_inner() {
        let t = tempfile::tempdir().unwrap();
        make_zip(&t.path().join("a.zip"), &[("src/lib/x", Some(b"x"))]);
        let loc = split_location(t.path().join("a.zip/src/lib").to_str().unwrap()).unwrap();
        assert_eq!(loc.archive, t.path().join("a.zip"));
        assert_eq!(loc.kind, ArchiveKind::Zip);
        assert_eq!(loc.inner, "src/lib");
        let root = split_location(t.path().join("a.zip").to_str().unwrap()).unwrap();
        assert_eq!(root.inner, "");
    }

    #[test]
    fn split_location_ignores_directories_and_missing_files() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("d.zip")).unwrap();
        let dir = format!("{}/", t.path().join("d.zip").display());
        assert_eq!(split_location(&dir), None);
        assert_eq!(
            split_location(t.path().join("nema.zip/x").to_str().unwrap()),
            None
        );
    }

    #[test]
    fn implicit_dirs_synthesized() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.zip");
        make_zip(&p, &[("a/b/c.txt", Some(b"hi"))]);
        let root = list(&p, ArchiveKind::Zip, "");
        assert_eq!(names(&root), ["a"]);
        assert!(root[0].is_dir);
        assert_eq!(root[0].mode, 0o40755);
        assert_ne!(root[0].mtime, 0);
        assert_eq!(names(&list(&p, ArchiveKind::Zip, "a")), ["b"]);
        assert_eq!(names(&list(&p, ArchiveKind::Zip, "a/b")), ["c.txt"]);
    }

    #[test]
    fn list_inner_errors() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.tar");
        make_tar(&p, &[("d/f.txt", Some(b"hi"))]);
        let idx = read::read_index(&p, ArchiveKind::Tar).unwrap();
        assert_eq!(
            list_inner(&idx, "nope"),
            Err(ListError::NotFound("nope".into()))
        );
        assert_eq!(
            list_inner(&idx, "d/f.txt"),
            Err(ListError::NotADirectory("d/f.txt".into()))
        );
    }

    #[test]
    fn appledouble_entries_are_hidden() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.zip");
        make_zip(
            &p,
            &[
                ("__MACOSX/._a", Some(b"x")),
                ("._a", Some(b"x")),
                ("a", Some(b"x")),
            ],
        );
        let v = list(&p, ArchiveKind::Zip, "");
        let hidden: Vec<(&str, bool)> = v.iter().map(|e| (e.name.as_str(), e.hidden)).collect();
        assert_eq!(hidden, [("__MACOSX", true), ("._a", true), ("a", false)]);
    }

    #[test]
    fn duplicates_last_wins() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.tar");
        make_tar(&p, &[("f", Some(b"one")), ("f", Some(b"three!"))]);
        let v = list(&p, ArchiveKind::Tar, "");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].size, 6);
    }

    #[test]
    fn names_are_nfc_and_backslash_is_not_a_separator() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.tar");
        make_tar(&p, &[("e\u{301}.txt", Some(b"x")), ("a\\b", Some(b"x"))]);
        let v = list(&p, ArchiveKind::Tar, "");
        assert_eq!(names(&v), ["a\\b", "\u{e9}.txt"]);
    }

    #[test]
    fn index_cache_reused_until_file_changes() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.zip");
        make_zip(&p, &[("a", Some(b"x"))]);
        let cache = IndexCache::new();
        let a = cache.get(&p, ArchiveKind::Zip).unwrap();
        let b = cache.get(&p, ArchiveKind::Zip).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        make_zip(&p, &[("a", Some(b"x")), ("bb", Some(b"yy"))]);
        let c = cache.get(&p, ArchiveKind::Zip).unwrap();
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!(c.entries.len(), 2);
        cache.invalidate(&p);
        let d = cache.get(&p, ArchiveKind::Zip).unwrap();
        assert!(!Arc::ptr_eq(&c, &d));
    }

    #[test]
    fn index_cache_keeps_at_most_eight_lru() {
        let t = tempfile::tempdir().unwrap();
        let cache = IndexCache::new();
        let paths: Vec<PathBuf> = (0..9).map(|i| t.path().join(format!("{i}.tar"))).collect();
        for p in &paths {
            make_tar(p, &[("a", Some(b"x"))]);
        }
        let first = cache.get(&paths[0], ArchiveKind::Tar).unwrap();
        for p in &paths[1..8] {
            cache.get(p, ArchiveKind::Tar).unwrap();
        }
        // Touch 0 so that 1 becomes the oldest, then overflow.
        cache.get(&paths[0], ArchiveKind::Tar).unwrap();
        cache.get(&paths[8], ArchiveKind::Tar).unwrap();
        assert_eq!(cache.state.lock().unwrap().map.len(), 8);
        assert!(Arc::ptr_eq(
            &first,
            &cache.get(&paths[0], ArchiveKind::Tar).unwrap()
        ));
        assert!(!cache.state.lock().unwrap().map.contains_key(&paths[1]));
    }

    #[test]
    fn missing_archive_file_is_not_found() {
        let cache = IndexCache::new();
        let r = cache.get(Path::new("/nonexistent-fxfm/a.zip"), ArchiveKind::Zip);
        assert!(matches!(r, Err(ArchiveError::NotFound(_))));
    }

    #[test]
    fn archive_error_serializes_kind_and_message() {
        let v = serde_json::to_value(ArchiveError::PasswordRequired).unwrap();
        assert_eq!(v["kind"], "passwordRequired");
        assert_eq!(v["message"], "password required");
        let v = serde_json::to_value(ArchiveError::Corrupt("x".into())).unwrap();
        assert_eq!(v["kind"], "corrupt");
        assert_eq!(v["message"], "corrupt archive: x");
        for (e, k) in [
            (ArchiveError::WrongPassword, "wrongPassword"),
            (ArchiveError::Unsupported("u".into()), "unsupported"),
            (ArchiveError::NotFound("n".into()), "notFound"),
            (ArchiveError::Exists("e".into()), "exists"),
            (ArchiveError::Io("i".into()), "io"),
            (ArchiveError::Cancelled, "cancelled"),
        ] {
            assert_eq!(serde_json::to_value(e).unwrap()["kind"], k);
        }
    }

    #[test]
    #[ignore]
    fn list_inner_100k_entries_is_fast() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("big.tar");
        let names: Vec<String> = (0..100_000)
            .map(|i| format!("d{}/f{i}.txt", i % 100))
            .collect();
        let items: Vec<(&str, Option<&[u8]>)> =
            names.iter().map(|n| (n.as_str(), Some(&b""[..]))).collect();
        make_tar(&p, &items);
        let start = std::time::Instant::now();
        let cache = IndexCache::new();
        let idx = cache.get(&p, ArchiveKind::Tar).unwrap();
        let v = list_inner(&idx, "d7").unwrap();
        assert_eq!(v.len(), 1000);
        assert!(start.elapsed().as_secs_f64() < 1.0, "{:?}", start.elapsed());
    }
}
