//! What is inside ZIP files (CBZ comics, EPUB books, plain ZIP) and 7z files (CB7 comics): the entries in reading order, one entry's bytes, its pictures' sizes, and packing pictures into a new CBZ or ZIP.
//! Archives read lately stay open (`open`), so a reader turning pages never opens the file or reads its index again.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Condvar, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// What one entry may hold before it is refused; the declared size can lie, so reads stop there too.
pub const ENTRY_LIMIT: u64 = 256 << 20;
const PICTURES: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp", "avif", "jxl", "tif", "tiff"];
/// How many archives stay open, and for how long unused: an open file can't be deleted outright on Windows.
const KEEP_OPEN: usize = 32;
const IDLE: Duration = Duration::from_secs(30);
/// A 7z is unpacked whole the first time an entry is read, unless what it holds is larger than this.
const UNPACK_LIMIT: u64 = 4 << 30;
/// Room reserved for an entry before reading it: its declared size, which can lie, up to this.
const RESERVE: u64 = 16 << 20;
/// How much of a picture is read for its size: enough for most, while a JPEG whose metadata is longer gets a second and a third, longer look.
const SHORT_HEAD: u64 = 8 << 10;
const HEAD: u64 = 64 << 10;
const LONG_HEAD: u64 = 2 << 20;
/// A longer `ComicInfo.xml` is read as an entry of its own, so that it doesn't swell every list.
const COMIC_INFO_LIMIT: u64 = 256 << 10;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub picture: bool,
}

/// A picture's size as it shows (a JPEG's stored turn applied), and whether it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub width: u32,
    pub height: u32,
    pub animated: bool,
}

/// `page2` before `page10`: runs of digits compare as numbers, the rest without case.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (m, n) = (take(&mut x), take(&mut y));
                let (mt, nt) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let o = mt.len().cmp(&nt.len()).then_with(|| mt.cmp(nt));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Reading order of paths, folder by folder, each name compared naturally: `Chapter 2 (b)/1.jpg` comes after `Chapter 2/9.jpg`, where comparing whole paths would put the space before the slash.
/// A folder's own files come before its subfolders, as a cover beside the chapters' folders is read first.
pub fn reading_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.split('/').peekable(), b.split('/').peekable());
    loop {
        match (x.next(), y.next()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(s), Some(t)) => match (x.peek().is_none(), y.peek().is_none()) {
                (true, false) => return Ordering::Less,
                (false, true) => return Ordering::Greater,
                _ => match natural_cmp(s, t) {
                    Ordering::Equal => {}
                    o => return o,
                },
            },
        }
    }
}

pub fn is_picture(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    PICTURES.contains(&ext.as_str())
}

/// Files a system left beside the real content: macOS forks, thumbnail caches.
pub(crate) fn is_noise(name: &str) -> bool {
    let l = name.to_lowercase();
    // `tar` and others name the entries of the folder they pack `./name`
    let l = l.strip_prefix("./").unwrap_or(&l);
    l.starts_with("__macosx/") || l.contains("/.") || l.starts_with('.') || l.ends_with("thumbs.db") || l.ends_with(".ds_store")
}

/// The extensions Curio reads inside.
pub const EXTS: &[&str] = &["zip", "cbz", "epub", "7z", "cb7"];

/// A 7z file, by its signature rather than its name.
/// How a 7z file starts.
const SEVEN_Z: [u8; 6] = *b"7z\xBC\xAF\x27\x1C";

pub(crate) fn is_7z(path: &Path) -> bool {
    let mut head = [0u8; 6];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head == SEVEN_Z
}

fn open_7z(path: &Path) -> Result<sevenz_rust::SevenZReader<std::fs::File>, String> {
    sevenz_rust::SevenZReader::open(path, sevenz_rust::Password::empty()).map_err(|e| format!("Not an archive Curio reads: {e}"))
}

/// Small reads are served from this much read ahead: a ZIP's index is read a few bytes at a time, thousands of calls to the system for a comic of 200 pages without it.
const READ_AHEAD: usize = 64 << 10;
/// What is read ahead first somewhere else in the file: a picture's own ZIP header and its short head in one read, as nothing more is wanted of it when pages are listed.
const READ_FIRST: usize = SHORT_HEAD as usize + 512;

/// Every entry but folders, with its size, read from the ZIP's central directory in one piece. Asking the zip crate for an entry's size reads that entry's own header inside the file too: a read at every page of a comic, all over the disk.
/// The names are the crate's (a Unicode name from its extra field, an old one decoded from its code page), in the directory's order; none when the directory doesn't read as the crate read it (a name twice, a layout it isn't), and the crate is asked instead.
fn central_entries(reader: &PosFile, z: &zip::ZipArchive<PosFile>, len: u64) -> Option<Vec<(String, u64)>> {
    let start = z.central_directory_start();
    let size = len.checked_sub(start).filter(|n| *n <= 64 << 20)? as usize;
    let mut dir = vec![0u8; size];
    let mut got = 0;
    while got < size {
        let n = reader.read_at(&mut dir[got..], start + got as u64).ok()?;
        if n == 0 {
            return None;
        }
        got += n;
    }
    let le16 = |b: &[u8], at: usize| u16::from_le_bytes([b[at], b[at + 1]]) as usize;
    let le32 = |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let mut out = Vec::with_capacity(z.len());
    let mut at = 0;
    for i in 0..z.len() {
        let head = dir.get(at..at + 46)?;
        if le32(head, 0) != 0x0201_4b50 {
            return None;
        }
        let (name_len, extra_len, comment_len) = (le16(head, 28), le16(head, 30), le16(head, 32));
        let extra = dir.get(at + 46 + name_len..at + 46 + name_len + extra_len)?;
        // as many records as the crate kept, in its order (checked after the loop), so the i-th is its i-th name
        let name = z.name_for_index(i)?;
        let mut size = le32(head, 24) as u64;
        if size == 0xFFFF_FFFF {
            // ZIP64: the real size leads its extra field
            let mut e = 0;
            size = loop {
                let field = extra.get(e..e + 4)?;
                let (id, n) = (le16(field, 0), le16(field, 2));
                if id == 1 {
                    break u64::from_le_bytes(extra.get(e + 4..e + 12)?.try_into().ok()?);
                }
                e += 4 + n;
            };
        }
        if !name.ends_with('/') && !name.ends_with('\\') {
            out.push((name.to_string(), size));
        }
        at += 46 + name_len + extra_len + comment_len;
    }
    // no more entries than the crate counted: one named twice it keeps once
    if dir.get(at..at + 4).is_some_and(|sig| le32(sig, 0) == 0x0201_4b50) {
        return None;
    }
    Some(out)
}

/// A file read at positions of its own, so clones read one open file at once from several threads; each clone reads ahead on its own.
struct PosFile {
    file: Arc<std::fs::File>,
    pos: u64,
    len: u64,
    ahead: Vec<u8>,
    ahead_at: u64,
}

impl PosFile {
    fn new(file: std::fs::File, len: u64) -> Self {
        PosFile { file: Arc::new(file), pos: 0, len, ahead: Vec::new(), ahead_at: 0 }
    }

    fn read_at(&self, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
        #[cfg(windows)]
        return std::os::windows::fs::FileExt::seek_read(&*self.file, buf, at);
        #[cfg(unix)]
        return std::os::unix::fs::FileExt::read_at(&*self.file, buf, at);
    }
}

impl Clone for PosFile {
    fn clone(&self) -> Self {
        PosFile { file: self.file.clone(), pos: self.pos, len: self.len, ahead: Vec::new(), ahead_at: 0 }
    }
}

impl Read for PosFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let held = self.pos >= self.ahead_at && self.pos < self.ahead_at + self.ahead.len() as u64;
        if !held {
            // a large read, such as a page's bytes, goes straight to the file
            if buf.len() >= READ_AHEAD {
                let n = self.read_at(buf, self.pos)?;
                self.pos += n as u64;
                return Ok(n);
            }
            let goes_on = !self.ahead.is_empty() && self.pos == self.ahead_at + self.ahead.len() as u64;
            let mut fresh = std::mem::take(&mut self.ahead);
            fresh.resize(if goes_on { READ_AHEAD } else { READ_FIRST.max(buf.len()) }, 0);
            let got = self.read_at(&mut fresh, self.pos)?;
            fresh.truncate(got);
            self.ahead = fresh;
            self.ahead_at = self.pos;
            if got == 0 {
                return Ok(0);
            }
        }
        let from = (self.pos - self.ahead_at) as usize;
        let n = buf.len().min(self.ahead.len() - from);
        buf[..n].copy_from_slice(&self.ahead[from..from + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for PosFile {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::End(n) => self.len as i128 + n as i128,
            SeekFrom::Current(n) => self.pos as i128 + n as i128,
        };
        if at < 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before the start"));
        }
        self.pos = at as u64;
        Ok(self.pos)
    }
}

/// A 7z unpacked into a folder of its own, entry by entry as they come out; the folder goes with the last holder.
struct Unpack {
    dir: PathBuf,
    state: Mutex<(HashMap<String, PathBuf>, bool)>,
    ready: Condvar,
    stop: AtomicBool,
}

impl Drop for Unpack {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// An archive as read once: its entries in reading order, its ZIP index with the file kept open, and its pictures' sizes once asked for.
pub struct Archive {
    path: PathBuf,
    stamp: (u64, Option<SystemTime>),
    entries: Vec<Entry>,
    zip: Option<zip::ZipArchive<PosFile>>,
    looks: OnceLock<HashMap<String, Look>>,
    unpack: OnceLock<Option<Arc<Unpack>>>,
    used: AtomicU64,
}

impl Drop for Archive {
    fn drop(&mut self) {
        if let Some(Some(u)) = self.unpack.get() {
            u.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

static STARTED: LazyLock<Instant> = LazyLock::new(Instant::now);
static OPEN: LazyLock<Mutex<Vec<Arc<Archive>>>> = LazyLock::new(|| {
    // archives nobody reads are closed after a while, by one thread for all of them
    std::thread::spawn(|| loop {
        std::thread::sleep(IDLE / 2);
        let now = STARTED.elapsed().as_secs();
        OPEN.lock().unwrap_or_else(|p| p.into_inner()).retain(|a| now.saturating_sub(a.used.load(std::sync::atomic::Ordering::Relaxed)) < IDLE.as_secs());
    });
    Mutex::new(Vec::new())
});

/// The archive at `path`, kept open from an earlier read while the file is unchanged.
pub fn open(path: &Path) -> Result<Arc<Archive>, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let stamp = (meta.len(), meta.modified().ok());
    let now = STARTED.elapsed().as_secs();
    {
        let mut open = OPEN.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(i) = open.iter().position(|a| a.path == path && a.stamp == stamp) {
            let a = open.remove(i);
            a.used.store(now, std::sync::atomic::Ordering::Relaxed);
            open.push(a.clone());
            return Ok(a);
        }
    }
    let a = Arc::new(Archive::read(path, stamp, now)?);
    let mut open = OPEN.lock().unwrap_or_else(|p| p.into_inner());
    open.retain(|o| o.path != path);
    open.push(a.clone());
    if open.len() > KEEP_OPEN {
        open.remove(0);
    }
    Ok(a)
}

impl Archive {
    fn read(path: &Path, stamp: (u64, Option<SystemTime>), now: u64) -> Result<Archive, String> {
        let mut a = Archive { path: path.to_path_buf(), stamp, entries: Vec::new(), zip: None, looks: OnceLock::new(), unpack: OnceLock::new(), used: AtomicU64::new(now) };
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut head = [0u8; 6];
        let mut file = PosFile::new(file, stamp.0);
        // straight from the file: through the read ahead, these six bytes would cost 64 KB
        if file.read_at(&mut head, 0).is_ok_and(|n| n == 6) && head == SEVEN_Z {
            let z = open_7z(path)?;
            a.entries = z.archive().files.iter().filter(|e| !e.is_directory && e.has_stream && !is_noise(&e.name)).map(|e| Entry { name: e.name.clone(), size: e.size, picture: is_picture(&e.name) }).collect();
        } else {
            file.pos = 0;
            let reader = file.clone();
            let mut z = zip::ZipArchive::new(file).map_err(|e| format!("Not an archive Curio reads: {e}"))?;
            let listed: Vec<(String, u64)> = match central_entries(&reader, &z, stamp.0) {
                Some(l) => l,
                None => (0..z.len()).filter_map(|i| z.by_index_raw(i).ok().filter(|e| !e.is_dir()).map(|e| (e.name().to_string(), e.size()))).collect(),
            };
            for (name, size) in listed {
                if !is_noise(&name) {
                    a.entries.push(Entry { picture: is_picture(&name), name, size });
                }
            }
            a.zip = Some(z);
        }
        a.entries.sort_by(|x, y| reading_cmp(&x.name, &y.name));
        Ok(a)
    }

    /// Every file inside, in reading order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// One entry's bytes; from several threads at once for a ZIP.
    pub fn read_entry(&self, name: &str) -> Result<Vec<u8>, String> {
        if let Some(z) = &self.zip {
            // one byte more than allowed, by which an entry larger than it says is known
            return read_zip(&mut z.clone(), name, ENTRY_LIMIT + 1);
        }
        let size = self.entries.iter().find(|e| e.name == name).map(|e| e.size).ok_or_else(|| format!("The archive has no {name}"))?;
        if size > ENTRY_LIMIT {
            return Err(format!("{name} is larger than {} MB", ENTRY_LIMIT >> 20));
        }
        if let Some(u) = self.unpacked() {
            if let Some(file) = wait_for(u, name) {
                return std::fs::read(file).map_err(|e| e.to_string());
            }
        }
        read_7z_entry(&self.path, name, size)
    }

    /// The text of a ZIP's `ComicInfo.xml`; a 7z would have to be unpacked for it.
    pub fn comic_info(&self) -> Option<String> {
        let mut z = self.zip.as_ref()?.clone();
        let info = self.entries.iter().find(|e| e.size < COMIC_INFO_LIMIT && e.name.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case("comicinfo.xml")))?;
        read_zip(&mut z, &info.name, COMIC_INFO_LIMIT).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    /// The pictures' sizes, read from their first bytes: every picture of a ZIP, and those of a 7z already unpacked.
    pub fn looks(&self) -> HashMap<String, Look> {
        if let Some(l) = self.looks.get() {
            return l.clone();
        }
        let Some(z) = &self.zip else {
            let Some(Some(u)) = self.unpack.get() else { return HashMap::new() };
            let state = u.state.lock().unwrap_or_else(|p| p.into_inner());
            let looks: HashMap<String, Look> = state.0.iter().filter(|(n, _)| is_picture(n)).filter_map(|(n, p)| Some((n.clone(), file_look(p)?))).collect();
            // kept once every entry is out, as later ones would be missing
            if state.1 {
                let _ = self.looks.set(looks.clone());
            }
            return looks;
        };
        let pictures: Vec<&Entry> = self.entries.iter().filter(|e| e.picture).collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        let chunk = pictures.len().div_ceil(threads).max(1);
        let looks = std::thread::scope(|s| {
            let jobs: Vec<_> = pictures
                .chunks(chunk)
                .map(|part| {
                    let mut z = z.clone();
                    s.spawn(move || part.iter().filter_map(|e| Some((e.name.clone(), zip_look(&mut z, e)?))).collect::<Vec<_>>())
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect::<HashMap<_, _>>()
        });
        self.looks.get_or_init(|| looks).clone()
    }

    /// A 7z's unpacking, begun the first time it is needed; none when it holds too much.
    fn unpacked(&self) -> Option<&Arc<Unpack>> {
        self.unpack
            .get_or_init(|| {
                let total = self.entries.iter().try_fold(0u64, |t, e| t.checked_add(e.size));
                if total.is_none_or(|t| t > UNPACK_LIMIT) {
                    return None;
                }
                let dir = unpack_root().join(format!("{:016x}", unpack_key(&self.path, self.stamp)));
                std::fs::create_dir_all(&dir).ok()?;
                let u = Arc::new(Unpack { dir, state: Mutex::new((HashMap::new(), false)), ready: Condvar::new(), stop: AtomicBool::new(false) });
                let (worker, path) = (u.clone(), self.path.clone());
                std::thread::spawn(move || unpack_all(&path, &worker));
                Some(u)
            })
            .as_ref()
    }
}

fn read_zip(z: &mut zip::ZipArchive<PosFile>, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let e = z.by_name(name).map_err(|_| format!("The archive has no {name}"))?;
    if e.size() > ENTRY_LIMIT {
        return Err(format!("{name} is larger than {} MB", ENTRY_LIMIT >> 20));
    }
    let mut buf = Vec::with_capacity(e.size().min(limit).min(RESERVE) as usize);
    e.take(limit).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.len() as u64 > ENTRY_LIMIT {
        return Err(format!("{name} is larger than {} MB", ENTRY_LIMIT >> 20));
    }
    Ok(buf)
}

fn file_look(path: &Path) -> Option<Look> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(HEAD as usize);
    (&mut f).take(HEAD).read_to_end(&mut buf).ok()?;
    if let Some(l) = head_look(&buf) {
        return Some(l);
    }
    if buf.len() as u64 == HEAD {
        f.take(LONG_HEAD - HEAD).read_to_end(&mut buf).ok()?;
        return head_look(&buf);
    }
    None
}

fn zip_look(z: &mut zip::ZipArchive<PosFile>, e: &Entry) -> Option<Look> {
    for limit in [SHORT_HEAD, HEAD, LONG_HEAD] {
        let head = read_zip(z, &e.name, limit).ok()?;
        let whole = e.size <= limit;
        // whether a PNG moves is said only before its pixels, which a long colour profile can push past a short head
        if let Some(l) = head_look(&head).filter(|_| whole || limit > SHORT_HEAD || !head.starts_with(b"\x89PNG") || find(&head, b"IDAT").is_some()) {
            return Some(l);
        }
        if whole {
            break;
        }
    }
    None
}

/// A picture's size and motion from its first bytes, without decoding it.
pub fn head_look(b: &[u8]) -> Option<Look> {
    let s = imagesize::blob_size(b).ok()?;
    let (w, h) = (s.width as u32, s.height as u32);
    if w == 0 || h == 0 {
        return None;
    }
    let turned = b.starts_with(&[0xFF, 0xD8])
        && exif::Reader::new().read_from_container(&mut std::io::Cursor::new(b)).ok().and_then(|x| x.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0))).is_some_and(|o| (5..=8).contains(&o));
    let (width, height) = if turned { (h, w) } else { (w, h) };
    Some(Look { width, height, animated: animated(b) })
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Whether a GIF, PNG, WebP or AVIF holds more than one frame, as its header says.
fn animated(b: &[u8]) -> bool {
    if b.starts_with(b"GIF8") {
        return find(b, b"NETSCAPE2.0").is_some();
    }
    if b.starts_with(b"\x89PNG") {
        return matches!((find(b, b"acTL"), find(b, b"IDAT")), (Some(a), Some(i)) if a < i);
    }
    if b.len() > 20 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" && &b[12..16] == b"VP8X" {
        return b[20] & 0x02 != 0;
    }
    b.len() > 12 && &b[4..8] == b"ftyp" && find(&b[8..b.len().min(64)], b"avis").is_some()
}

fn unpack_root() -> PathBuf {
    static ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
        let root = std::env::temp_dir().join("curio-unpacked");
        // left behind by a run that ended without tidying up
        if let Ok(rd) = std::fs::read_dir(&root) {
            let day = SystemTime::now() - Duration::from_secs(86_400);
            for e in rd.flatten() {
                if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < day) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        root
    });
    ROOT.clone()
}

fn unpack_key(path: &Path, stamp: (u64, Option<SystemTime>)) -> u64 {
    use std::hash::{Hash, Hasher};
    // a folder for each opening: the one before may still be unpacking, and removes its own when it stops
    static OPENED: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path, stamp.0, stamp.1, std::process::id(), OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).hash(&mut h);
    h.finish()
}

fn unpack_all(path: &Path, u: &Unpack) {
    let mut n = 0usize;
    // what was written, since declared sizes can lie
    let mut written = 0u64;
    let result = open_7z(path).map(|mut z| {
        z.for_each_entries(|e, r| {
            if u.stop.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok(false);
            }
            if e.is_directory || !e.has_stream || e.size > ENTRY_LIMIT || is_noise(&e.name) {
                return Ok(true);
            }
            n += 1;
            let file = u.dir.join(n.to_string());
            let mut buf = Vec::with_capacity(e.size.min(RESERVE) as usize);
            r.take(ENTRY_LIMIT + 1).read_to_end(&mut buf)?;
            written += buf.len() as u64;
            if written > UNPACK_LIMIT {
                return Ok(false);
            }
            if buf.len() as u64 <= ENTRY_LIMIT && std::fs::write(&file, &buf).is_ok() {
                u.state.lock().unwrap_or_else(|p| p.into_inner()).0.insert(e.name.clone(), file);
                u.ready.notify_all();
            }
            Ok(true)
        })
    });
    if let Err(e) = result {
        crate::core::system::logging::warn(&format!("Unpacking {} stopped: {e}", path.display()));
    }
    u.state.lock().unwrap_or_else(|p| p.into_inner()).1 = true;
    u.ready.notify_all();
}

/// Where an entry of an unpacking 7z lands, once it does; none when unpacking ended without it.
fn wait_for(u: &Unpack, name: &str) -> Option<PathBuf> {
    let mut state = u.state.lock().unwrap_or_else(|p| p.into_inner());
    loop {
        if let Some(p) = state.0.get(name) {
            return Some(p.clone());
        }
        if state.1 {
            return None;
        }
        let (s, timeout) = u.ready.wait_timeout(state, Duration::from_secs(120)).unwrap_or_else(|p| p.into_inner());
        if timeout.timed_out() {
            return None;
        }
        state = s;
    }
}

/// One entry of a 7z read on its own: a solid archive decodes what comes before it, and reading stops once it is found.
fn read_7z_entry(path: &Path, name: &str, size: u64) -> Result<Vec<u8>, String> {
    let mut z = open_7z(path)?;
    let mut found = None;
    z.for_each_entries(|e, r| {
        if e.name != name {
            return Ok(true);
        }
        let mut buf = Vec::with_capacity(size.min(RESERVE) as usize);
        r.take(ENTRY_LIMIT + 1).read_to_end(&mut buf)?;
        found = Some(buf);
        Ok(false)
    })
    .map_err(|e| e.to_string())?;
    found.filter(|b| b.len() as u64 <= ENTRY_LIMIT).ok_or_else(|| format!("Couldn't read {name}"))
}

/// Every file inside, in reading order.
pub fn list(path: &Path) -> Result<Vec<Entry>, String> {
    Ok(open(path)?.entries.clone())
}

/// The ZIP archive's comment, if it is a ZIP with a non-empty comment (reuses the open archive handle).
pub fn zip_comment(path: &Path) -> Option<String> {
    let a = open(path).ok()?;
    let c = a.zip.as_ref()?.comment();
    (!c.is_empty()).then(|| String::from_utf8_lossy(c).into_owned())
}

/// One entry's bytes.
pub fn read(path: &Path, name: &str) -> Result<Vec<u8>, String> {
    open(path)?.read_entry(name)
}

/// The first picture inside in reading order, for the archive's thumbnail.
pub fn first_picture(path: &Path) -> Option<Vec<u8>> {
    let a = open(path).ok()?;
    let first = a.entries.iter().find(|e| e.picture && e.size <= 64 << 20)?;
    // a 7z is read up to that entry alone: reading an entry otherwise unpacks the whole archive, as turning pages wants
    if a.zip.is_none() && a.unpack.get().is_none() {
        return read_7z_entry(path, &first.name, first.size).ok();
    }
    a.read_entry(&first.name).ok()
}

/// Packs files into a new ZIP at `out`, each under its name, in the order given; pictures are stored as they are, as compressing them gains nothing.
pub fn create(out: &Path, files: &[(String, std::path::PathBuf)]) -> Result<(), String> {
    let partial = out.with_extension("partial");
    let result = (|| {
        let mut w = zip::ZipWriter::new(std::fs::File::create(&partial).map_err(|e| e.to_string())?);
        for (name, path) in files {
            let method = if is_picture(name) { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
            let opts = zip::write::SimpleFileOptions::default().compression_method(method).large_file(std::fs::metadata(path).map(|m| m.len() > u32::MAX as u64).unwrap_or(false));
            w.start_file(name.as_str(), opts).map_err(|e| e.to_string())?;
            let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
            std::io::copy(&mut f, &mut w).map_err(|e| e.to_string())?;
        }
        w.finish().map_err(|e| e.to_string())?.flush().map_err(|e| e.to_string())
    })();
    match result {
        Ok(()) => std::fs::rename(&partial, out).map_err(|e| e.to_string()),
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e)
        }
    }
}
