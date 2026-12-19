//! Archives as folders: location parsing, index and listing.

pub(crate) mod iso;
pub mod pack;
pub mod read;
#[cfg(test)]
pub(crate) mod testutil;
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
    Gz,
    SevenZ,
    /// ISO 9660 disc image, read-only.
    Iso,
}

impl ArchiveKind {
    /// Recognizes a supported archive by file name, case-insensitively.
    pub fn from_name(name: &str) -> Option<ArchiveKind> {
        let n = name.to_lowercase();
        if n.ends_with(".tar.gz") || n.ends_with(".tgz") {
            Some(ArchiveKind::TarGz)
        } else if n.ends_with(".tar.bz2") || n.ends_with(".tbz2") || n.ends_with(".tbz") {
            Some(ArchiveKind::TarBz2)
        } else if n.ends_with(".tar.xz") || n.ends_with(".txz") {
            Some(ArchiveKind::TarXz)
        } else if n.ends_with(".gz") {
            Some(ArchiveKind::Gz)
        } else if n.ends_with(".tar") {
            Some(ArchiveKind::Tar)
        } else if n.ends_with(".zip") {
            Some(ArchiveKind::Zip)
        } else if n.ends_with(".7z") {
            Some(ArchiveKind::SevenZ)
        } else if n.ends_with(".iso") {
            Some(ArchiveKind::Iso)
        } else {
            None
        }
    }
}

impl ArchiveKind {
    /// A tar archive, plain or compressed as a whole.
    pub fn is_tar(self) -> bool {
        matches!(
            self,
            ArchiveKind::Tar | ArchiveKind::TarGz | ArchiveKind::TarBz2 | ArchiveKind::TarXz
        )
    }

    /// Compressed as one stream: reading anything means decompressing from the start.
    pub fn is_stream_compressed(self) -> bool {
        matches!(
            self,
            ArchiveKind::TarGz | ArchiveKind::TarBz2 | ArchiveKind::TarXz | ArchiveKind::Gz
        )
    }
}

/// The tar stream of a tar archive of `kind` read from `r` (decompressed as needed).
pub(crate) fn tar_decoder<'a, R: std::io::Read + 'a>(
    kind: ArchiveKind,
    r: R,
) -> Box<dyn std::io::Read + 'a> {
    match kind {
        ArchiveKind::TarGz => Box::new(flate2::read::GzDecoder::new(r)),
        ArchiveKind::TarBz2 => Box::new(bzip2::read::MultiBzDecoder::new(r)),
        ArchiveKind::TarXz => Box::new(lzma_rust2::XzReader::new(r, true)),
        _ => Box::new(r),
    }
}

/// A compressing writer for a tar archive of `kind`; `finish` ends the stream.
pub(crate) enum TarSink<W: std::io::Write> {
    Plain(W),
    Gz(flate2::write::GzEncoder<W>),
    Bz2(bzip2::write::BzEncoder<W>),
    Xz(lzma_rust2::XzWriter<W>),
}

impl<W: std::io::Write> TarSink<W> {
    pub(crate) fn new(kind: ArchiveKind, w: W) -> std::io::Result<Self> {
        Ok(match kind {
            ArchiveKind::TarGz => TarSink::Gz(flate2::write::GzEncoder::new(
                w,
                flate2::Compression::default(),
            )),
            ArchiveKind::TarBz2 => TarSink::Bz2(bzip2::write::BzEncoder::new(
                w,
                bzip2::Compression::default(),
            )),
            ArchiveKind::TarXz => TarSink::Xz(
                lzma_rust2::XzWriter::new(w, lzma_rust2::XzOptions::with_preset(6))
                    .map_err(std::io::Error::other)?,
            ),
            _ => TarSink::Plain(w),
        })
    }

    pub(crate) fn finish(self) -> std::io::Result<W> {
        match self {
            TarSink::Plain(w) => Ok(w),
            TarSink::Gz(e) => e.finish(),
            TarSink::Bz2(e) => e.finish(),
            TarSink::Xz(e) => e.finish().map_err(std::io::Error::other),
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
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            TarSink::Plain(w) => w.flush(),
            TarSink::Gz(e) => e.flush(),
            TarSink::Bz2(e) => e.flush(),
            TarSink::Xz(e) => e.flush().map_err(std::io::Error::other),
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

fn opened_by_content(path: &Path) -> Option<ArchiveKind> {
    let map = BY_CONTENT.lock().unwrap_or_else(|e| e.into_inner());
    map.as_ref()?.get(path).copied()
}

/// Recognizes the archive in `path` by its content and, when it is one, lets its location be
/// entered like an archive with a known extension. `Ok(None)`: not a supported archive.
pub fn open_by_content(path: &Path) -> Result<Option<ArchiveKind>, ArchiveError> {
    let kind = sniff(path)?;
    if let Some(k) = kind {
        let mut map = BY_CONTENT.lock().unwrap_or_else(|e| e.into_inner());
        map.get_or_insert_with(HashMap::new)
            .insert(path.to_path_buf(), k);
    }
    Ok(kind)
}

/// The archive kind by the first bytes of the file (and its end, for zip files with a prefix
/// such as self-extracting ones).
pub fn sniff(path: &Path) -> Result<Option<ArchiveKind>, ArchiveError> {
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
        return Err(ArchiveError::Unsupported(
            "RAR archives are not supported".into(),
        ));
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
    if starts(b"BZh") {
        let f = reopen().map_err(|e| read::io_err(&e, path))?;
        let b = inner(&mut bzip2::read::BzDecoder::new(f));
        return Ok(is_tar(&b).then_some(ArchiveKind::TarBz2));
    }
    if starts(&[0xFD, b'7', b'z', b'X', b'Z', 0]) {
        let f = reopen().map_err(|e| read::io_err(&e, path))?;
        let b = inner(&mut *tar_decoder(ArchiveKind::TarXz, f));
        return Ok(is_tar(&b).then_some(ArchiveKind::TarXz));
    }
    if len >= 16 * 2048 + 6 {
        let mut vd = [0u8; 6];
        f.seek(SeekFrom::Start(16 * 2048))
            .and_then(|_| f.read_exact(&mut vd))
            .map_err(|e| read::io_err(&e, path))?;
        if &vd[1..6] == b"CD001" {
            return Ok(Some(ArchiveKind::Iso));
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
            ArchiveKind::from_name(&name.to_string_lossy()).or_else(|| opened_by_content(&cur))
        else {
            continue;
        };
        if is_regular_file(&cur) {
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
            ArchiveKind::SevenZ,
            ArchiveKind::Iso,
        ] {
            let p = t.path().join(format!("{kind:?}.xyz"));
            build(kind, &p, items);
            assert_eq!(sniff(&p).unwrap(), Some(kind), "{kind:?}");
        }
        let gz = t.path().join("plain.dat");
        super::testutil::make_gz(&gz, Some("a.txt"), b"x");
        assert_eq!(sniff(&gz).unwrap(), Some(ArchiveKind::Gz));
        let txt = t.path().join("notes.xyz");
        std::fs::write(&txt, b"just text").unwrap();
        assert_eq!(sniff(&txt).unwrap(), None);
        let empty = t.path().join("empty.xyz");
        std::fs::write(&empty, b"").unwrap();
        assert_eq!(sniff(&empty).unwrap(), None);
        let rar = t.path().join("r.xyz");
        std::fs::write(&rar, b"Rar!\x1a\x07\x01\x00rest").unwrap();
        assert!(matches!(sniff(&rar), Err(ArchiveError::Unsupported(_))));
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
        assert_eq!(ArchiveKind::from_name("x.rar"), None);
        assert_eq!(ArchiveKind::from_name("x.bz2"), None);
        assert_eq!(ArchiveKind::from_name("x.tar.bz2"), Some(TarBz2));
        assert_eq!(ArchiveKind::from_name("x.TBZ2"), Some(TarBz2));
        assert_eq!(ArchiveKind::from_name("x.tbz"), Some(TarBz2));
        assert_eq!(ArchiveKind::from_name("x.tar.xz"), Some(TarXz));
        assert_eq!(ArchiveKind::from_name("x.txz"), Some(TarXz));
        assert_eq!(ArchiveKind::from_name("x.xz"), None);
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
