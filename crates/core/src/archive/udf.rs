//! Read-only UDF file systems on disc images (ECMA-167 / OSTA UDF 1.02–2.01), as on DVDs and
//! Windows install images, whose files are only in UDF. Physical and sparable partitions are
//! read; the metadata partition of UDF 2.50+ (Blu-ray) is not.

use std::collections::HashSet;
use std::path::Path;

use super::iso::{Image, IsoEntry};
use super::ArchiveError;

const SECTOR: u64 = 2048;
const MAX_ENTRIES: usize = 2_000_000;
const MAX_DEPTH: usize = 128;
const MAX_DIR_BYTES: u64 = 64 << 20;
/// A link target longer than this is cut (extraction keeps 4096 bytes anyway).
const MAX_LINK_BYTES: u64 = 4096;
/// Continuation extents of one allocation descriptor list.
const MAX_AD_CONTINUATIONS: usize = 64;

const TAG_PD: u16 = 5;
const TAG_LVD: u16 = 6;
const TAG_TD: u16 = 8;
const TAG_FSD: u16 = 256;
const TAG_FID: u16 = 257;
const TAG_FE: u16 = 261;
const TAG_EFE: u16 = 266;

fn corrupt(msg: &str) -> ArchiveError {
    ArchiveError::Corrupt(format!("UDF: {msg}"))
}

fn bytes(b: &[u8], at: usize, n: usize) -> Result<&[u8], ArchiveError> {
    b.get(at..at.checked_add(n).ok_or_else(|| corrupt("bad length"))?)
        .ok_or_else(|| corrupt("record runs past its block"))
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, ArchiveError> {
    let s = bytes(b, at, 2)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, ArchiveError> {
    let s = bytes(b, at, 4)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn u64_at(b: &[u8], at: usize) -> Result<u64, ArchiveError> {
    Ok(u32_at(b, at)? as u64 | (u32_at(b, at + 4)? as u64) << 32)
}

fn tag_id(b: &[u8]) -> u16 {
    u16_at(b, 0).unwrap_or(0)
}

/// `long_ad`: extent length (low 30 bits), logical block, partition reference.
fn long_ad(b: &[u8], at: usize) -> Result<(u32, u32, u16), ArchiveError> {
    Ok((u32_at(b, at)?, u32_at(b, at + 4)?, u16_at(b, at + 8)?))
}

/// Unix time of a UDF timestamp (12 bytes), corrected by its time zone when it has one.
fn timestamp(b: &[u8]) -> i64 {
    let Ok(t) = bytes(b, 0, 12) else { return 0 };
    let type_tz = u16::from_le_bytes([t[0], t[1]]);
    let year = i16::from_le_bytes([t[2], t[3]]) as i64;
    let mut secs = super::iso::days_from_civil(year, t[4] as i64, t[5] as i64) * 86400
        + t[6] as i64 * 3600
        + t[7] as i64 * 60
        + t[8] as i64;
    let tz = (type_tz & 0x0FFF) as i16;
    // 12-bit signed minutes; -2047 means "not specified".
    let tz = if tz & 0x0800 != 0 { tz - 0x1000 } else { tz };
    if type_tz >> 12 == 1 && tz != -2047 {
        secs -= tz as i64 * 60;
    }
    secs
}

/// A `dstring`/file identifier: compression id 8 (one byte per character) or 16 (UTF-16BE).
fn dchars(b: &[u8]) -> String {
    match b.split_first() {
        Some((8, rest)) => rest.iter().map(|&c| c as char).collect(),
        Some((16, rest)) => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::new(),
    }
}

/// UDF permission bits (other, group, owner in groups of five) as a Unix mode.
fn unix_mode(p: u32) -> u32 {
    (p >> 10 & 7) << 6 | (p >> 5 & 7) << 3 | (p & 7)
}

struct Volume<'a> {
    img: Image,
    path: &'a Path,
    /// Logical block size of the volume.
    block: u64,
    /// Start (in sectors) of each partition map entry's partition.
    starts: Vec<u64>,
}

/// One file entry, decoded.
struct Node {
    file_type: u8,
    size: u64,
    mtime: i64,
    mode: Option<u32>,
    /// Byte runs of the data; `None`: parts not recorded (sparse), not readable here.
    extents: Option<Vec<(u64, u64)>>,
}

impl Volume<'_> {
    fn read(&mut self, off: u64, len: u64) -> Result<Vec<u8>, ArchiveError> {
        self.img.read_at(off, len, self.path)
    }

    fn byte_of(&self, part: u16, lbn: u32) -> Result<u64, ArchiveError> {
        let start = self
            .starts
            .get(part as usize)
            .ok_or_else(|| corrupt("unknown partition"))?;
        Ok((start + lbn as u64) * SECTOR)
    }

    fn node(&mut self, part: u16, lbn: u32) -> Result<Node, ArchiveError> {
        let at = self.byte_of(part, lbn)?;
        let b = self.read(at, self.block)?;
        let (info, mtime, ea_at, base) = match tag_id(&b) {
            TAG_FE => (56, 84, 168, 176),
            TAG_EFE => (56, 92, 208, 216),
            _ => return Err(corrupt("missing file entry")),
        };
        let file_type = *bytes(&b, 16 + 11, 1)?.first().unwrap_or(&0);
        let flags = u16_at(&b, 16 + 18)?;
        let size = u64_at(&b, info)?;
        let l_ea = u32_at(&b, ea_at)? as usize;
        let l_ad = u32_at(&b, ea_at + 4)? as usize;
        let ads_at = base + l_ea;
        let perm = u32_at(&b, 44)?;
        // An embedded file holds at most its descriptor area, whatever `size` says.
        let size = if flags & 7 == 3 {
            size.min(l_ad as u64)
        } else {
            size
        };
        let node = |extents| Node {
            file_type,
            size,
            mtime: timestamp(bytes(&b, mtime, 12).unwrap_or(&[])),
            mode: Some(unix_mode(perm)),
            extents,
        };
        let extents = match flags & 7 {
            // Embedded: the data is the descriptor area of this block.
            3 => {
                bytes(&b, ads_at, l_ad)?;
                Some(vec![(at + ads_at as u64, size)])
            }
            kind @ (0 | 1) => {
                let ads = bytes(&b, ads_at, l_ad)?.to_vec();
                self.allocation(part, &ads, kind == 1, size)?
            }
            _ => return Err(corrupt("extended allocation descriptors are not supported")),
        };
        Ok(node(extents))
    }

    /// Byte runs from short (`long` false) or long allocation descriptors, cut to `size`.
    fn allocation(
        &mut self,
        part: u16,
        ads: &[u8],
        long: bool,
        size: u64,
    ) -> Result<Option<Vec<(u64, u64)>>, ArchiveError> {
        let step = if long { 16 } else { 8 };
        let mut list = ads.to_vec();
        let mut out = Vec::new();
        let mut left = size;
        let mut sparse = false;
        let mut continued = 0;
        let mut i = 0;
        while left > 0 && i + step <= list.len() {
            let raw = u32_at(&list, i)?;
            let (len, kind) = ((raw & 0x3FFF_FFFF) as u64, raw >> 30);
            let lbn = u32_at(&list, i + 4)?;
            let p = if long { u16_at(&list, i + 8)? } else { part };
            i += step;
            if len == 0 {
                break;
            }
            if kind == 3 {
                continued += 1;
                if continued > MAX_AD_CONTINUATIONS {
                    return Err(corrupt("too many allocation extents"));
                }
                let at = self.byte_of(p, lbn)?;
                let b = self.read(at, len.min(self.block))?;
                // An allocation extent descriptor (tag 258): 24 bytes, then the descriptors.
                let n = u32_at(&b, 20)? as usize;
                list = bytes(&b, 24, n)?.to_vec();
                i = 0;
                continue;
            }
            let take = len.min(left);
            if kind == 0 {
                out.push((self.byte_of(p, lbn)?, take));
            } else {
                sparse = true;
            }
            left -= take;
        }
        if left > 0 {
            return Err(corrupt("file data is shorter than its size"));
        }
        Ok((!sparse).then_some(out))
    }

    /// The bytes of `extents`, at most `limit` of them: extents may all point at the same
    /// data, so their lengths add up to far more than the image.
    fn read_extents(
        &mut self,
        extents: &[(u64, u64)],
        limit: u64,
    ) -> Result<Vec<u8>, ArchiveError> {
        let mut out = Vec::new();
        for &(off, len) in extents {
            let room = limit - out.len() as u64;
            if room == 0 {
                break;
            }
            out.extend(self.read(off, len.min(room))?);
        }
        Ok(out)
    }
}

struct Walker<'a> {
    vol: Volume<'a>,
    out: Vec<IsoEntry>,
    seen: HashSet<(u16, u32)>,
}

impl Walker<'_> {
    fn dir(&mut self, part: u16, lbn: u32, prefix: &str, depth: usize) -> Result<(), ArchiveError> {
        if depth > MAX_DEPTH || !self.seen.insert((part, lbn)) {
            return Ok(());
        }
        let node = self.vol.node(part, lbn)?;
        if node.size > MAX_DIR_BYTES {
            return Err(corrupt("directory too large"));
        }
        let ext = node
            .extents
            .ok_or_else(|| corrupt("directory not recorded"))?;
        let data = self.vol.read_extents(&ext, MAX_DIR_BYTES)?;
        let mut subdirs = Vec::new();
        let mut at = 0;
        while at + 38 <= data.len() {
            if tag_id(&data[at..]) != TAG_FID {
                break;
            }
            let chars = data[at + 18];
            let l_fi = data[at + 19] as usize;
            let (_, child_lbn, child_part) = long_ad(&data, at + 20)?;
            let l_iu = u16_at(&data, at + 36)? as usize;
            let name_at = at + 38 + l_iu;
            let name = dchars(bytes(&data, name_at, l_fi)?);
            at = (name_at + l_fi + 3) & !3;
            // Deleted (4) or parent (8) entries are not listed.
            if chars & 0x0C != 0
                || name.is_empty()
                || name.contains('/')
                || name == "."
                || name == ".."
            {
                continue;
            }
            if self.out.len() >= MAX_ENTRIES {
                return Err(corrupt("too many entries"));
            }
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let child = self.vol.node(child_part, child_lbn)?;
            let is_dir = chars & 0x02 != 0 || child.file_type == 4;
            let link = if child.file_type == 12 {
                let ext = child.extents.clone().unwrap_or_default();
                Some(link_target(&self.vol.read_extents(&ext, MAX_LINK_BYTES)?))
            } else {
                None
            };
            self.out.push(IsoEntry {
                path: path.clone(),
                is_dir,
                size: if is_dir || link.is_some() {
                    0
                } else {
                    child.size
                },
                mtime: child.mtime,
                mode: child.mode,
                interleaved: child.extents.is_none(),
                extents: child.extents.unwrap_or_default(),
                link,
            });
            if is_dir {
                subdirs.push((child_part, child_lbn, path));
            }
        }
        // Only one directory's data in memory at a time, whatever the depth.
        drop(data);
        for (child_part, child_lbn, path) in subdirs {
            self.dir(child_part, child_lbn, &path, depth + 1)?;
        }
        Ok(())
    }
}

/// A symlink's path components (ECMA-167 4/14.16) as a `/`-separated target. Some writers
/// (macOS hdiutil) store the plain target text instead; data that is not a valid component
/// list is taken as that.
fn link_target(b: &[u8]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut absolute = false;
    let mut at = 0;
    while at < b.len() {
        let (Some(&kind), Some(&len)) = (b.get(at), b.get(at + 1)) else {
            return String::from_utf8_lossy(b).into_owned();
        };
        let Some(ident) = b.get(at + 4..at + 4 + len as usize) else {
            return String::from_utf8_lossy(b).into_owned();
        };
        match kind {
            1 | 2 => {
                absolute = true;
                parts.clear();
            }
            3 => parts.push("..".into()),
            4 => parts.push(".".into()),
            5 => parts.push(dchars(ident)),
            _ => return String::from_utf8_lossy(b).into_owned(),
        }
        at += 4 + len as usize;
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// The UDF tree of the image at `path`.
pub(crate) fn walk(path: &Path) -> Result<Vec<IsoEntry>, ArchiveError> {
    let mut vol = Volume {
        img: Image::open(path)?,
        path,
        block: SECTOR,
        starts: Vec::new(),
    };
    let avdp = vol.read(256 * SECTOR, SECTOR)?;
    if tag_id(&avdp) != 2 {
        return Err(corrupt("no anchor volume descriptor"));
    }
    let vds_len = (u32_at(&avdp, 16)? as u64).min(64 * SECTOR);
    let vds_at = u32_at(&avdp, 20)? as u64 * SECTOR;
    let mut partitions: Vec<(u16, u64)> = Vec::new();
    let mut lvd: Option<Vec<u8>> = None;
    for i in 0..vds_len / SECTOR {
        let d = vol.read(vds_at + i * SECTOR, SECTOR)?;
        match tag_id(&d) {
            TAG_PD => partitions.push((u16_at(&d, 22)?, u32_at(&d, 188)? as u64)),
            TAG_LVD if lvd.is_none() => lvd = Some(d),
            TAG_TD => break,
            _ => {}
        }
    }
    let lvd = lvd.ok_or_else(|| corrupt("no logical volume"))?;
    vol.block = u32_at(&lvd, 212)? as u64;
    if vol.block != SECTOR {
        return Err(ArchiveError::Unsupported(format!(
            "UDF block size {} is not supported",
            vol.block
        )));
    }
    let maps = u32_at(&lvd, 268)?;
    let mut at = 440;
    for _ in 0..maps.min(64) {
        let (kind, len) = (
            *bytes(&lvd, at, 1)?.first().unwrap_or(&0),
            *bytes(&lvd, at + 1, 1)?.first().unwrap_or(&0) as usize,
        );
        let number = match kind {
            1 => u16_at(&lvd, at + 4)?,
            2 => {
                let id = bytes(&lvd, at + 5, 23)?;
                if !id.starts_with(b"*UDF Sparable Partition") {
                    return Err(ArchiveError::Unsupported(format!(
                        "UDF partition type {:?} is not supported",
                        String::from_utf8_lossy(id).trim_end_matches('\0')
                    )));
                }
                u16_at(&lvd, at + 38)?
            }
            _ => return Err(corrupt("unknown partition map")),
        };
        let start = partitions
            .iter()
            .find(|(n, _)| *n == number)
            .map(|(_, s)| *s)
            .ok_or_else(|| corrupt("partition map without partition"))?;
        vol.starts.push(start);
        at += len.max(6);
    }
    let (_, fsd_lbn, fsd_part) = long_ad(&lvd, 248)?;
    let fsd_at = vol.byte_of(fsd_part, fsd_lbn)?;
    let fsd = vol.read(fsd_at, SECTOR)?;
    if tag_id(&fsd) != TAG_FSD {
        return Err(corrupt("no file set descriptor"));
    }
    let (_, root_lbn, root_part) = long_ad(&fsd, 400)?;
    let mut w = Walker {
        vol,
        out: Vec::new(),
        seen: HashSet::new(),
    };
    w.dir(root_part, root_lbn, "", 0)?;
    Ok(w.out)
}

#[cfg(test)]
mod link_tests {
    #[test]
    fn link_targets_from_components_or_plain_text() {
        // Root, then "usr", then "..", then "a.txt" as an 8-bit identifier.
        let mut c = vec![2, 0, 0, 0, 5, 4, 0, 0, 8, b'u', b's', b'r', 3, 0, 0, 0];
        c.extend([5, 6, 0, 0, 8, b'a', b'.', b't', b'x', b't']);
        assert_eq!(super::link_target(&c), "/usr/../a.txt");
        assert_eq!(super::link_target(b"a.txt"), "a.txt");
        assert_eq!(super::link_target(b""), "");
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::process::Command;

    use crate::ops::{ConflictAnswer, ConflictInfo, ErrorAnswer, OpObserver, Progress};

    struct Quiet;
    impl OpObserver for Quiet {
        fn progress(&self, _p: &Progress) {}
        fn conflict(&self, _c: &ConflictInfo) -> ConflictAnswer {
            panic!("no conflicts expected")
        }
        fn error(&self, path: &str, msg: &str) -> ErrorAnswer {
            panic!("{path}: {msg}")
        }
        fn is_cancelled(&self) -> bool {
            false
        }
    }

    /// hdiutil writes UDF-only images (`-udf` alone): what Windows install images look like.
    fn udf_image(t: &std::path::Path) -> std::path::PathBuf {
        image(t, &["-udf"])
    }

    fn image(t: &std::path::Path, fs: &[&str]) -> std::path::PathBuf {
        let src = t.join("src");
        if src.exists() {
            std::fs::remove_dir_all(&src).unwrap();
        }
        std::fs::create_dir_all(src.join("dir/sub")).unwrap();
        std::fs::write(src.join("a.txt"), b"hello\n").unwrap();
        std::fs::write(src.join("dir/big.bin"), vec![b'x'; 300_000]).unwrap();
        std::fs::write(src.join("dir/šđ ✌.txt"), "č").unwrap();
        std::os::unix::fs::symlink("a.txt", src.join("link")).unwrap();
        let out = t.join(format!("u{}.iso", fs.join("")));
        let _ = std::fs::remove_dir_all(t.join("src.done"));
        let ok = Command::new("hdiutil")
            .args(["makehybrid", "-quiet"])
            .args(fs)
            .arg("-o")
            .arg(&out)
            .arg(&src)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        out
    }

    #[test]
    fn udf_only_images_list_and_extract() {
        use crate::archive::{read::extract, read::read_index, ArchiveKind};
        let t = tempfile::tempdir().unwrap();
        let img = udf_image(t.path());
        // Ctrl+PgDn and Enter on a .img find it by its UDF descriptors.
        assert_eq!(crate::archive::sniff(&img).unwrap(), Some(ArchiveKind::Iso));
        let idx = read_index(&img, ArchiveKind::Iso).unwrap();
        let mut names: Vec<&str> = idx.entries.iter().map(|e| e.path.as_str()).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "a.txt",
                "dir",
                "dir/big.bin",
                "dir/sub",
                "dir/šđ ✌.txt",
                "link"
            ]
        );
        let big = idx
            .entries
            .iter()
            .find(|e| e.path == "dir/big.bin")
            .unwrap();
        assert_eq!(big.size, 300_000);
        let dest = t.path().join("out");
        std::fs::create_dir(&dest).unwrap();
        extract(&img, ArchiveKind::Iso, &["".into()], &dest, None, &Quiet).unwrap();
        assert_eq!(std::fs::read(dest.join("a.txt")).unwrap(), b"hello\n");
        assert_eq!(
            std::fs::read(dest.join("dir/big.bin")).unwrap().len(),
            300_000
        );
        assert_eq!(
            std::fs::read_to_string(dest.join("dir/šđ ✌.txt")).unwrap(),
            "č"
        );
        assert_eq!(
            std::fs::read_link(dest.join("link")).unwrap(),
            std::path::Path::new("a.txt")
        );
    }

    #[test]
    fn hybrid_images_read_the_udf_tree() {
        let t = tempfile::tempdir().unwrap();
        let img = image(t.path(), &["-iso", "-udf"]);
        let idx = crate::archive::read::read_index(&img, crate::archive::ArchiveKind::Iso).unwrap();
        assert!(idx.entries.iter().any(|e| e.path == "dir/šđ ✌.txt"));
    }

    #[test]
    fn damaged_udf_images_give_errors_not_panics() {
        let t = tempfile::tempdir().unwrap();
        let img = udf_image(t.path());
        let data = std::fs::read(&img).unwrap();
        for cut in [256 * 2048 + 100, 257 * 2048, 300 * 2048, data.len() - 4096] {
            let p = t.path().join("cut.iso");
            std::fs::write(&p, &data[..cut.min(data.len())]).unwrap();
            let _ = crate::archive::read::read_index(&p, crate::archive::ArchiveKind::Iso);
        }
        // Garbage over every descriptor after the anchor.
        let mut bad = data.clone();
        for b in bad[257 * 2048..].iter_mut().step_by(7) {
            *b ^= 0x5A;
        }
        let p = t.path().join("bad.iso");
        std::fs::write(&p, &bad).unwrap();
        let _ = crate::archive::read::read_index(&p, crate::archive::ArchiveKind::Iso);
    }
}
