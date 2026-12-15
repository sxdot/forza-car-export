//! Where the game files come from: folders, Xbox 360 disc images, STFS / SVOD content packages and zips.
//! All of them end up in one index keyed by the path below `Media/`, so several discs and DLC can be combined.
use crate::rd::{be32, le16, le32};
use crate::zip::Zip;
use anyhow::{anyhow, bail, Context, Result};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub trait ReadAt: Send + Sync {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> Result<()>;
    fn len(&self) -> u64;
}

struct DiskFile(Mutex<File>, u64);

impl DiskFile {
    fn open(p: &Path) -> Result<Self> {
        let f = File::open(p).with_context(|| format!("opening {}", p.display()))?;
        let n = f.metadata()?.len();
        Ok(DiskFile(Mutex::new(f), n))
    }
}

impl ReadAt for DiskFile {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> Result<()> {
        if off + buf.len() as u64 > self.1 {
            bail!("the file is incomplete (wanted byte {} of {})", off + buf.len() as u64, self.1);
        }
        let mut f = self.0.lock().map_err(|_| anyhow!("file lock"))?;
        f.seek(SeekFrom::Start(off))?;
        Ok(f.read_exact(buf)?)
    }
    fn len(&self) -> u64 {
        self.1
    }
}

/// A file already in memory, e.g. a package that came inside a .zip.
struct Memory(Vec<u8>);

impl ReadAt for Memory {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> Result<()> {
        let d = self.0.get(off as usize..off as usize + buf.len()).context("the package is incomplete")?;
        buf.copy_from_slice(d);
        Ok(())
    }
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
}

type Source = Arc<dyn ReadAt>;

#[derive(Clone)]
enum Loc {
    Disk(PathBuf),
    Range(Source, u64, u64),
    Blocks(Source, Arc<Stfs>, usize),
    Zipped(Arc<Zip>, usize),
}

impl Loc {
    fn read(&self) -> Result<Vec<u8>> {
        match self {
            Loc::Disk(p) => std::fs::read(p).with_context(|| format!("reading {}", p.display())),
            Loc::Range(s, o, n) => {
                let mut v = vec![0; *n as usize];
                s.read_at(*o, &mut v)?;
                Ok(v)
            }
            Loc::Blocks(s, t, i) => t.read(&**s, *i),
            Loc::Zipped(z, i) => z.read(&z.entries[*i]),
        }
    }
}

#[derive(Default)]
pub struct Files {
    map: BTreeMap<String, (String, Loc)>,
    pub notes: Vec<String>,
    /// The Xbox title ID of the content packages in here.
    package_title: Option<u32>,
}

/// Key of a file: lower case path after the last `media/`.
fn key(path: &str) -> String {
    let p = path.replace('\\', "/").to_lowercase();
    match p.rfind("media/") {
        Some(i) if i == 0 || p.as_bytes()[i - 1] == b'/' => p[i + 6..].to_string(),
        _ => p.trim_start_matches('/').to_string(),
    }
}

fn file_name(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

impl Files {
    pub fn open(paths: &[PathBuf]) -> Result<Files> {
        let mut f = Files::default();
        for p in paths {
            f.add(p).with_context(|| format!("{}", p.display()))?;
        }
        Ok(f)
    }

    /// Which game these files belong to (its Xbox title ID), from the game's program or a content package.
    pub fn title(&self) -> Option<u32> {
        self.read("default.xex").and_then(Result::ok).and_then(|d| xex_title(&d)).or(self.package_title)
    }

    /// Adds the files of another source of the same game; what is here already stays.
    pub fn merge(&mut self, other: Files) {
        for (k, v) in other.map {
            self.map.entry(k).or_insert(v);
        }
        self.notes.extend(other.notes);
        self.package_title = self.package_title.or(other.package_title);
    }

    fn put(&mut self, path: &str, loc: Loc) {
        let name = file_name(path).to_string();
        self.map.entry(key(path)).or_insert((name, loc));
    }

    fn add(&mut self, p: &Path) -> Result<()> {
        if p.is_dir() {
            let mut all = Vec::new();
            walk(p, 0, &mut all);
            // A lone car / wheel folder is fine too: its parent's name makes the key.
            let base = p.parent().unwrap_or(p);
            for f in all {
                let rel = f.strip_prefix(base).unwrap_or(&f).to_string_lossy().replace('\\', "/");
                self.put(&rel, Loc::Disk(f.clone()));
                let l = rel.to_lowercase();
                if (l.contains("/content/") || !file_name(&l).contains('.')) && is_package(&f) {
                    self.try_package(&f);
                } else if l.ends_with(".iso") {
                    let src: Source = Arc::new(DiskFile::open(&f)?);
                    if let Err(e) = self.add_disc(src) {
                        self.notes.push(format!("{}: {e:#}", f.display()));
                    }
                } else if is_pack_zip(&l) {
                    let data = std::fs::read(&f)?;
                    self.add_zip(data, &rel);
                }
            }
            return Ok(());
        }
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        if is_package(p) {
            return self.add_package(p);
        }
        if name.to_lowercase().ends_with(".zip") {
            // one car, a wheel or a content pack; its neighbours supply wheels, database and shared textures
            let z = Zip::parse(std::fs::read(p)?)?;
            if z.entries.iter().any(|e| e.name.to_lowercase().contains("media/")) {
                self.add_zip_parsed(z);
                return Ok(());
            }
            // a download with the package inside: 4D530910/00000002/7C0F4C...
            let mut found = false;
            for e in z.entries.iter().filter(|e| !file_name(&e.name).contains('.') && !e.name.ends_with('/')) {
                let d = z.read(e)?;
                if d.len() > 0xA000 && d.first_chunk().is_some_and(is_magic) {
                    self.add_stfs(Arc::new(Memory(d)))?;
                    found = true;
                }
            }
            if found {
                return Ok(());
            }
            let abs = std::fs::canonicalize(p)?;
            if let Some(media) = abs.parent().and_then(|d| d.parent()).filter(|m| m.join("wheels").is_dir() || m.join("Wheels").is_dir()) {
                self.add(media)?;
                self.map.retain(|k, _| !(k.contains("cars/") && k.ends_with(".zip") && file_name(k) != name.to_lowercase() && file_name(k) != "shared.zip"));
            }
            self.map.insert(format!("cars/{}", name.to_lowercase()), (name, Loc::Disk(abs)));
            return Ok(());
        }
        self.add_disc(Arc::new(DiskFile::open(p)?))
    }

    fn try_package(&mut self, p: &Path) {
        if let Err(e) = self.add_package(p) {
            self.notes.push(format!("{}: {e:#}", p.display()));
        }
    }

    fn add_package(&mut self, p: &Path) -> Result<()> {
        let src: Source = Arc::new(DiskFile::open(p)?);
        let mut h = vec![0u8; 0x1712.min(src.len() as usize)];
        src.read_at(0, &mut h)?;
        if h.len() >= 0x3AD && be32(&h, 0x3A9) == 1 {
            return self.add_disc(Arc::new(Svod::open(p, &h)?));
        }
        self.add_stfs(src)
    }

    fn add_stfs(&mut self, src: Source) -> Result<()> {
        let t = Arc::new(Stfs::open(&*src)?);
        let mut id = [0u8; 4];
        src.read_at(0x360, &mut id)?;
        self.package_title.get_or_insert(u32::from_be_bytes(id));
        for i in 0..t.entries.len() {
            if t.entries[i].folder {
                continue;
            }
            let path = t.path(i)?;
            let loc = Loc::Blocks(src.clone(), t.clone(), i);
            if is_pack_zip(&path.to_lowercase()) {
                let data = loc.read()?;
                self.add_zip(data, &path);
            }
            self.put(&path, loc);
        }
        Ok(())
    }

    fn add_zip(&mut self, data: Vec<u8>, name: &str) {
        match Zip::parse(data) {
            Ok(z) => self.add_zip_parsed(z),
            Err(e) => self.notes.push(format!("{name}: {e:#}")),
        }
    }

    fn add_zip_parsed(&mut self, z: Zip) {
        let z = Arc::new(z);
        for i in 0..z.entries.len() {
            self.put(&z.entries[i].name.clone(), Loc::Zipped(z.clone(), i));
        }
    }

    /// An Xbox 360 disc image (GDFX), plain or with the video partition in front.
    fn add_disc(&mut self, src: Source) -> Result<()> {
        let base = [0u64, 0xFD9_0000, 0x208_0000, 0x1830_0000]
            .into_iter()
            .find(|b| {
                let mut m = [0u8; 20];
                src.read_at(b + 0x10000, &mut m).is_ok() && &m == b"MICROSOFT*XBOX*MEDIA"
            })
            .ok_or_else(|| anyhow!("not an Xbox 360 disc image, game folder, car zip or content package"))?;
        let mut h = [0u8; 8];
        src.read_at(base + 0x10014, &mut h)?;
        let mut dirs = vec![(String::new(), le32(&h, 0), le32(&h, 4))];
        let mut seen_dirs = HashSet::new();
        while let Some((prefix, sector, size)) = dirs.pop() {
            if size == 0 || size > 1 << 26 || !seen_dirs.insert(sector) {
                continue;
            }
            let mut d = vec![0u8; size as usize];
            src.read_at(base + sector as u64 * 2048, &mut d)?;
            let mut todo = vec![0usize];
            let mut seen = HashSet::new();
            while let Some(o) = todo.pop() {
                if o + 14 > d.len() || !seen.insert(o) || le16(&d, o) == 0xffff {
                    continue;
                }
                for side in [le16(&d, o), le16(&d, o + 2)] {
                    if side != 0 {
                        todo.push(side as usize * 4);
                    }
                }
                let (s, z, attr, n) = (le32(&d, o + 4), le32(&d, o + 8), d[o + 12], d[o + 13] as usize);
                let Some(name) = d.get(o + 14..o + 14 + n) else { continue };
                let path = format!("{prefix}{}", String::from_utf8_lossy(name));
                if attr & 0x10 != 0 {
                    dirs.push((path + "/", s, z));
                    continue;
                }
                let at = base + s as u64 * 2048;
                let mut magic = [0u8; 4];
                let l = path.to_lowercase();
                if l.contains("content/") && z > 0xA000 && src.read_at(at, &mut magic).is_ok() && is_magic(&magic) {
                    let part: Source = Arc::new(Slice(src.clone(), at, z as u64));
                    if let Err(e) = self.add_stfs(part) {
                        self.notes.push(format!("{path}: {e:#}"));
                    }
                }
                self.put(&path, Loc::Range(src.clone(), at, z as u64));
            }
        }
        Ok(())
    }

    /// (path key, real file name) of every file whose key passes the test.
    pub fn list(&self, f: impl Fn(&str) -> bool) -> Vec<(String, String)> {
        self.map.iter().filter(|(k, _)| f(k)).map(|(k, v)| (k.clone(), v.0.clone())).collect()
    }

    /// A car or wheel by its key without `.zip`, e.g. `wheels/aud_r8gt_11`: the zip of a disc or the folder of a content pack.
    pub fn archive(&self, path: &str) -> Option<Result<Zip>> {
        if let Some(d) = self.read(&format!("{path}.zip")) {
            return Some(d.and_then(Zip::parse));
        }
        let dir = format!("{}/", path.to_lowercase());
        let inside = |k: &str| {
            let i = k.find(&dir).filter(|i| *i == 0 || k.as_bytes()[i - 1] == b'/')?;
            Some(i + dir.len()).filter(|i| !k[*i..].contains('/'))
        };
        let list: Vec<_> = self.map.iter().filter(|(k, _)| inside(k).is_some()).map(|(_, (name, loc))| loc.read().map(|d| (name.clone(), d))).collect();
        (!list.is_empty()).then(|| Ok(Zip::from_files(list.into_iter().collect::<Result<_>>()?)))
    }

    /// Reads a file by the end of its key, e.g. `wheels/aud_r8gt_11.zip`.
    pub fn read(&self, path: &str) -> Option<Result<Vec<u8>>> {
        let k = path.to_lowercase();
        let hit = self.map.get(&k).or_else(|| {
            let tail = format!("/{k}");
            self.map.iter().find(|(x, _)| x.ends_with(&tail)).map(|(_, v)| v)
        })?;
        Some(hit.1.read())
    }
}

/// The title ID in an Xbox 360 program's execution info (that header is never encrypted).
fn xex_title(d: &[u8]) -> Option<u32> {
    let word = |o: usize| (o + 4 <= d.len()).then(|| be32(d, o));
    if !d.starts_with(b"XEX2") {
        return None;
    }
    (0..word(20)?.min(256) as usize).map(|i| 24 + i * 8).find(|o| word(*o) == Some(0x40006)).and_then(|o| word(word(o + 4)? as usize + 12))
}

fn walk(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 10 || out.len() > 200_000 {
        return;
    }
    let Ok(list) = std::fs::read_dir(d) else { return };
    let mut v: Vec<_> = list.flatten().map(|e| e.path()).collect();
    v.sort();
    for p in v {
        if p.is_symlink() && p.is_dir() {
            continue;
        }
        if p.is_dir() { walk(&p, depth + 1, out) } else { out.push(p) }
    }
}

fn is_magic(m: &[u8; 4]) -> bool {
    matches!(m, b"CON " | b"LIVE" | b"PIRS")
}

fn is_package(p: &Path) -> bool {
    let mut m = [0u8; 4];
    File::open(p).and_then(|mut f| f.read_exact(&mut m)).is_ok() && is_magic(&m)
}

/// Content packs keep their files in `<offer>_pri_<n>.zip`.
fn is_pack_zip(l: &str) -> bool {
    l.ends_with(".zip") && file_name(l).contains("_pri_")
}

struct Slice(Source, u64, u64);
impl ReadAt for Slice {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> Result<()> {
        if off + buf.len() as u64 > self.2 {
            bail!("read past the end of a package");
        }
        self.0.read_at(self.1 + off, buf)
    }
    fn len(&self) -> u64 {
        self.2
    }
}

// ---------------------------------------------------------------------------------------------- STFS

const BLOCK: u64 = 0x1000;

pub struct Stfs {
    first: u64,
    shift: u32,
    entries: Vec<StfsEntry>,
}

struct StfsEntry {
    name: String,
    folder: bool,
    consecutive: bool,
    start: u64,
    parent: usize,
    size: u64,
}

fn le24(d: &[u8], o: usize) -> u64 {
    d[o] as u64 | (d[o + 1] as u64) << 8 | (d[o + 2] as u64) << 16
}

impl Stfs {
    fn open(s: &dyn ReadAt) -> Result<Stfs> {
        let mut h = vec![0u8; 0x400];
        s.read_at(0, &mut h)?;
        if h[0x379] != 0x24 {
            bail!("unknown package volume");
        }
        let first = (be32(&h, 0x340) as u64 + BLOCK - 1) & !(BLOCK - 1);
        let mut t = Stfs { first, shift: 1 - (h[0x37B] & 1) as u32, entries: vec![] };
        let blocks = le16(&h, 0x37C) as u64;
        let table = t.chain(s, le24(&h, 0x37E), blocks * BLOCK, false)?;
        for e in table.chunks_exact(0x40) {
            let n = (e[0x28] & 0x3F) as usize;
            if n == 0 {
                break;
            }
            t.entries.push(StfsEntry {
                name: String::from_utf8_lossy(&e[..n.min(0x28)]).to_string(),
                folder: e[0x28] & 0x80 != 0,
                consecutive: e[0x28] & 0x40 != 0,
                start: le24(e, 0x2F),
                parent: u16::from_be_bytes([e[0x32], e[0x33]]) as usize,
                size: be32(e, 0x34) as u64,
            });
        }
        Ok(t)
    }

    fn path(&self, i: usize) -> Result<String> {
        let mut p = self.entries[i].name.clone();
        let mut up = self.entries[i].parent;
        for _ in 0..64 {
            if up == 0xFFFF {
                break;
            }
            let e = self.entries.get(up).context("damaged package file table")?;
            p = format!("{}/{p}", e.name);
            up = e.parent;
        }
        Ok(p)
    }

    fn read(&self, s: &dyn ReadAt, i: usize) -> Result<Vec<u8>> {
        let e = &self.entries[i];
        self.chain(s, e.start, e.size, e.consecutive)
    }

    fn backing(&self, b: u64) -> u64 {
        let mut r = (((b + 170) / 170) << self.shift) + b;
        if b >= 170 {
            r += ((b + 28900) / 28900) << self.shift;
        }
        if b >= 28900 {
            r += 1 << self.shift;
        }
        r
    }

    fn level0(&self, b: u64) -> u64 {
        if b < 170 {
            return 0;
        }
        let n = (b / 170) * if self.shift == 0 { 0xAB } else { 0xAC } + ((b / 28900 + 1) << self.shift);
        if b / 28900 == 0 { n } else { n + (1 << self.shift) }
    }

    fn chain(&self, s: &dyn ReadAt, start: u64, size: u64, consecutive: bool) -> Result<Vec<u8>> {
        if size > s.len() {
            bail!("damaged package (file larger than the package)");
        }
        let mut out = Vec::with_capacity(size as usize);
        let mut buf = [0u8; BLOCK as usize];
        let mut b = start;
        while (out.len() as u64) < size {
            s.read_at(self.first + self.backing(b) * BLOCK, &mut buf)?;
            let take = (size - out.len() as u64).min(BLOCK) as usize;
            out.extend_from_slice(&buf[..take]);
            if consecutive {
                b += 1;
            } else if (out.len() as u64) < size {
                let at = self.first + self.level0(b) * BLOCK + (b % 170) * 0x18;
                let mut e = [0u8; 0x18];
                s.read_at(at, &mut e)?;
                if self.shift == 1 && Sha1::digest(buf)[..] != e[..20] {
                    s.read_at(at + BLOCK, &mut e)?;
                }
                b = (e[0x15] as u64) << 16 | (e[0x16] as u64) << 8 | e[0x17] as u64;
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------- SVOD

/// A disc image split over `<package>.data/Data0000...` with hash blocks in between (after Xenia).
/// NOT tested on a real package yet. The caller checks the GDFX magic, so a wrong mapping is an error, not garbage.
struct Svod {
    files: Vec<DiskFile>,
    start: u64,
    enhanced: bool,
    base: u64,
}

impl Svod {
    fn open(p: &Path, h: &[u8]) -> Result<Svod> {
        let dir = PathBuf::from(format!("{}.data", p.display()));
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .with_context(|| format!("this package keeps its files in {}", dir.display()))?
            .flatten()
            .map(|e| e.path())
            .collect();
        names.sort();
        let files = names.iter().map(|p| DiskFile::open(p)).collect::<Result<Vec<_>>>()?;
        let first = files.first().context("empty package")?;
        let magic = |o: u64| {
            let mut m = [0u8; 20];
            first.read_at(o, &mut m).is_ok() && &m == b"MICROSOFT*XBOX*MEDIA"
        };
        let base = if magic(0x2000) || magic(0x12000) { 0 } else if magic(0xD000) { 0xB000 } else { 0 };
        Ok(Svod { files, start: le24(h, 0x379 + 28), enhanced: h[0x379 + 24] & 0x40 != 0, base })
    }

    fn sector(&self, n: u64, off: usize, buf: &mut [u8]) -> Result<()> {
        let t = (n + if self.enhanced { 2 } else { 0 }).checked_sub(self.start * 2).context("sector before the package")?;
        let (mut file, fb) = ((t / 0x14388) as usize, t % 0x14388);
        let l0 = fb / 0x198 + 1;
        let mut at = fb * 0x800 + l0 * 0x1000 + (l0 / 0xA1C4 + 1) * 0x1000 + self.base;
        if at >= 0xA29_0000 {
            file += 1;
            at = at % 0xA29_0000 + 0x2000;
        }
        self.files.get(file).context("package data file missing")?.read_at(at + off as u64, buf)
    }
}

impl ReadAt for Svod {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> Result<()> {
        let mut done = 0;
        while done < buf.len() {
            let o = off + done as u64;
            let within = (o % 2048) as usize;
            let n = (2048 - within).min(buf.len() - done);
            self.sector(o / 2048, within, &mut buf[done..done + n])?;
            done += n;
        }
        Ok(())
    }
    fn len(&self) -> u64 {
        self.files.iter().map(|f| f.1).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_of_a_program() {
        let mut d = vec![0u8; 80];
        d[..4].copy_from_slice(b"XEX2");
        d[23] = 2;
        d[24..32].copy_from_slice(&[0, 0, 0x10, 1, 0, 0, 0, 0]);
        d[32..40].copy_from_slice(&[0, 4, 0, 6, 0, 0, 0, 48]);
        d[60..64].copy_from_slice(&[0x4D, 0x53, 0x09, 0x10]);
        assert_eq!(xex_title(&d), Some(0x4D53_0910));
        assert_eq!(xex_title(&d[..62]), None);
    }
}
