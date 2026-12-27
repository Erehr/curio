//! A copy for the player that is watched while FFmpeg makes it: its pieces, each of a second or more, are kept as they come and handed to the page (`web/src/formats/converting.js`).
//! One run makes all of it from the start, for the file that stays. Where someone jumps ahead of it, another makes what is watched from there, and the first gives way to it.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex, MutexGuard};
use serde_json::json;

use crate::core::media::{ffmpeg, mp4};
use crate::core::system::process;

/// How long a page waits for one answer before it asks again.
const WAIT: Duration = Duration::from_secs(1);
/// One answer has at least a piece, and no more once it has this many bytes.
const ANSWER: usize = 4 << 20;
/// A place this many seconds past what is made is waited for rather than made apart.
const SOON: f64 = 4.0;
/// The run ahead goes until it has this many seconds more than was asked for, and the other one while it rests.
const ENOUGH: f64 = 30.0;
/// How long after the last question nobody is watching any more.
const LEFT: Duration = Duration::from_secs(60);
/// Copied video begins at a key frame, which some containers find only when looked for from earlier.
const KEY_BEFORE: f64 = 12.0;
/// Times closer than this are the same.
const SAME: f64 = 0.01;
/// The whole of a film may take hours on a slow computer.
const LONGEST: Duration = Duration::from_secs(24 * 60 * 60);
const UNFINISHED: &str = ".pieces";

static GOING: LazyLock<Mutex<HashMap<PathBuf, Arc<Making>>>> = LazyLock::new(Default::default);

/// How a copy is made, whose pieces FFmpeg prints.
#[derive(Clone)]
pub(super) struct Recipe {
    pub(super) ff: PathBuf,
    pub(super) src: PathBuf,
    /// Which streams it takes, and how each is written.
    pub(super) made: Vec<String>,
    /// The video isn't encoded anew.
    pub(super) copied: bool,
    /// By its name in `web/src/platform/player.js`.
    pub(super) video: String,
    /// Whether it has any, which is AAC then.
    pub(super) sound: bool,
    /// None where nobody can watch it yet, as a player has to know.
    pub(super) duration: Option<f64>,
}

impl Recipe {
    fn args(&self, from: Option<f64>) -> Vec<String> {
        let mut args: Vec<String> = ["-y", "-v", "error"].map(String::from).to_vec();
        if let Some(from) = from {
            // with the times they have in the whole
            args.extend(["-ss".into(), format!("{from:.3}"), "-copyts".into(), "-start_at_zero".into()]);
        }
        args.extend(ffmpeg::input(&self.src));
        args.extend(self.made.iter().cloned());
        args.extend(["-movflags", "+frag_keyframe+delay_moov+default_base_moof+frag_discont", "-f", "mp4", "pipe:1"].map(String::from));
        args
    }
}

/// A fragment that begins with a key frame, by the seconds it shows and where it is in the run's file.
#[derive(Clone, Copy)]
struct Piece {
    from: f64,
    to: f64,
    at: u64,
    len: usize,
}

/// What one run of FFmpeg has made so far.
struct Run {
    begun: f64,
    path: PathBuf,
    file: Option<std::fs::File>,
    size: u64,
    /// Not a whole box yet.
    held: Vec<u8>,
    /// The boxes every piece needs before it.
    head: Vec<u8>,
    tracks: mp4::Tracks,
    /// The first box of the next piece.
    next: Vec<u8>,
    pieces: Vec<Piece>,
    /// It ended, at the end of the video or before.
    over: Option<bool>,
    stop: Arc<AtomicBool>,
}

impl Run {
    fn new(place: &Path, begun: f64) -> Result<Run, String> {
        let path = place.with_extension(format!("{:016x}{UNFINISHED}", fastrand::u64(..)));
        let file = Some(std::fs::File::create(&path).map_err(|e| e.to_string())?);
        Ok(Run { begun, path, file, size: 0, held: vec![], head: vec![], tracks: Default::default(), next: vec![], pieces: vec![], over: None, stop: Default::default() })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.size += bytes.len() as u64;
        self.file.as_mut().ok_or("the run ended")?.write_all(bytes).map_err(|e| e.to_string())
    }

    /// Takes what FFmpeg printed; true once there is another piece.
    fn feed(&mut self, bytes: &[u8]) -> Result<bool, String> {
        self.held.extend_from_slice(bytes);
        let had = self.pieces.len();
        while let Some((kind, len)) = mp4::whole_box(&self.held) {
            let b: Vec<u8> = self.held.drain(..len).collect();
            match &kind {
                b"ftyp" | b"moov" => {
                    self.write(&b)?;
                    self.head.extend_from_slice(&b);
                    if &kind == b"moov" {
                        self.tracks = mp4::tracks(&b);
                    }
                }
                b"moof" => self.next = b,
                b"mdat" if !self.next.is_empty() => {
                    let first = std::mem::take(&mut self.next);
                    let (from, to) = mp4::span(&first, &self.tracks).ok_or("a piece without times")?;
                    let at = self.size;
                    self.write(&first)?;
                    self.write(&b)?;
                    self.pieces.push(Piece { from, to, at, len: first.len() + b.len() });
                }
                _ => {}
            }
        }
        Ok(self.pieces.len() > had)
    }

    fn end(&self) -> f64 {
        // copied video begins earlier than it was asked to
        self.pieces.last().map_or(self.begun, |p| p.to.max(self.begun))
    }

    /// Has the place, or will soon.
    fn near(&self, from: f64) -> bool {
        let more = self.over.is_none() || from < self.end() - SAME;
        more && from >= self.begun - SAME && from <= self.end() + SOON || self.over == Some(true) && from >= self.begun - SAME
    }

    /// The pieces that show what is at `from` and after.
    fn at(&self, from: f64) -> &[Piece] {
        let first = self.pieces.partition_point(|p| p.to <= from + SAME);
        let mut bytes = 0;
        let count = self.pieces[first..].iter().take_while(|p| {
            let fits = bytes == 0 || bytes + p.len <= ANSWER;
            bytes += p.len;
            fits
        });
        &self.pieces[first..first + count.count()]
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // closed first, or Windows keeps it
        self.file = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

#[derive(Default)]
struct State {
    recipe: Option<Recipe>,
    whole: Option<Run>,
    ahead: Option<Run>,
    /// What was asked for last, and when.
    asked: Option<(f64, Instant)>,
    /// Whether the copy came to be, once that is known.
    ended: Option<bool>,
}

impl State {
    fn left(&self) -> bool {
        self.asked.is_none_or(|(_, t)| t.elapsed() > LEFT)
    }

    /// The run that has the place; none where one has to begin there.
    fn run_for(&self, from: f64) -> Option<&Run> {
        let ahead = self.ahead.as_ref();
        // one that made nothing there wouldn't the next time
        let in_vain = ahead.is_some_and(|a| a.over == Some(false) && a.pieces.is_empty() && (a.begun - from).abs() < SOON);
        ahead.filter(|a| a.near(from)).or_else(|| self.whole.as_ref().filter(|w| w.near(from) || in_vain))
    }
}

/// A copy being made, by whoever asked first, for all who watch it.
#[derive(Default)]
pub(crate) struct Making {
    place: PathBuf,
    state: Mutex<State>,
    news: Condvar,
}

/// The copy that is being made at `place`, or was a moment ago.
pub(crate) fn of(place: &Path) -> Option<Arc<Making>> {
    GOING.lock().get(place).cloned()
}

/// Joins those who make it.
pub(crate) fn enter(place: &Path) -> Arc<Making> {
    let mut going = GOING.lock();
    if let Some(m) = going.get(place).filter(|m| m.state.lock().ended.is_none()) {
        return m.clone();
    }
    let new = Arc::new(Making { place: place.to_path_buf(), ..Default::default() });
    going.insert(place.to_path_buf(), new.clone());
    new
}

/// Whether nobody makes it yet, which the caller does then.
pub(crate) fn claim(place: &Path) -> bool {
    let mut going = GOING.lock();
    if going.contains_key(place) {
        return false;
    }
    going.insert(place.to_path_buf(), Arc::new(Making { place: place.to_path_buf(), ..Default::default() }));
    true
}

/// An answer to the page: how long what is said of it is, then that, then the pieces.
fn told(said: serde_json::Value, pieces: &[u8]) -> Vec<u8> {
    let said = said.to_string();
    [&(said.len() as u32).to_le_bytes(), said.as_bytes(), pieces].concat()
}

/// The answer where the file at the usual address plays by itself, or nobody can watch it before it is whole.
pub(crate) fn plain() -> Vec<u8> {
    told(json!({"plain": true}), &[])
}

/// The answer while there is nothing to watch.
pub(crate) fn nothing_yet() -> Vec<u8> {
    told(json!({}), &[])
}

impl Making {
    /// Makes the copy as a file of pieces, for the caller to put together; `Err` with why not.
    pub(super) fn run(&self, recipe: Recipe, stop: &AtomicBool) -> Result<PathBuf, String> {
        let whole = Run::new(&self.place, 0.0)?;
        let (path, args, ff) = (whole.path.clone(), recipe.args(None), recipe.ff.clone());
        {
            let mut st = self.state.lock();
            (st.recipe, st.whole, st.ahead) = (Some(recipe), Some(whole), None);
        }
        let mut wrong = None;
        let stopped = || stop.load(Ordering::Relaxed);
        let r = process::run_streamed(&ff.to_string_lossy(), &args, LONGEST, &stopped, &mut |bytes| {
            let mut st = self.state.lock();
            match st.whole.as_mut().map_or(Ok(false), |w| w.feed(bytes)) {
                Ok(true) => drop(self.news.notify_all()),
                Ok(false) => {}
                Err(e) => wrong = wrong.take().or(Some(e)),
            }
            // FFmpeg waits as long as nobody reads what it prints, and leaves the computer to the run that is watched
            while !stopped() && st.ahead.as_ref().is_some_and(|a| a.over.is_none() && st.asked.is_some_and(|(at, t)| a.end() < at + ENOUGH && t.elapsed() < LEFT)) {
                self.news.wait_for(&mut st, WAIT);
            }
        })?;
        if let Some(e) = wrong {
            return Err(e);
        }
        if r.status != Some(0) {
            return Err(r.stderr.trim().to_string());
        }
        if let Some(w) = self.state.lock().whole.as_mut() {
            // FFmpeg calls that a success too
            if w.pieces.is_empty() {
                return Err("there is no video in it".into());
            }
            (w.over, w.file) = (Some(true), None);
        }
        self.news.notify_all();
        Ok(path)
    }

    pub(crate) fn is_over(&self) -> bool {
        self.state.lock().ended.is_some()
    }

    /// Another run, which makes the video from `from` on.
    fn go_ahead(self: &Arc<Self>, st: &mut State, from: f64) {
        let Some(recipe) = st.recipe.clone() else { return };
        // the one before makes room first
        st.ahead = None;
        let Ok(run) = Run::new(&self.place, from) else { return };
        let stop = run.stop.clone();
        st.ahead = Some(run);
        let me = self.clone();
        std::thread::spawn(move || {
            fn mine<'a>(st: &'a mut MutexGuard<State>, stop: &Arc<AtomicBool>) -> Option<&'a mut Run> {
                st.ahead.as_mut().filter(|a| Arc::ptr_eq(&a.stop, stop))
            }
            let args = recipe.args(Some(if recipe.copied { (from - KEY_BEFORE).max(0.0) } else { from }));
            let stopped = || stop.load(Ordering::Relaxed);
            let r = process::run_streamed(&recipe.ff.to_string_lossy(), &args, LONGEST, &stopped, &mut |bytes| {
                let mut st = me.state.lock();
                match mine(&mut st, &stop).map_or(Ok(false), |a| a.feed(bytes)) {
                    Ok(true) => drop(me.news.notify_all()),
                    Ok(false) => {}
                    Err(_) => stop.store(true, Ordering::Relaxed),
                }
                while !stopped() {
                    if st.left() {
                        stop.store(true, Ordering::Relaxed);
                    }
                    let at = st.asked.map_or(0.0, |(at, _)| at);
                    if !mine(&mut st, &stop).is_some_and(|a| a.end() >= at + ENOUGH) {
                        break;
                    }
                    me.news.wait_for(&mut st, WAIT);
                }
            });
            let mut st = me.state.lock();
            let whole = r.is_ok_and(|r| r.status == Some(0)) && !stopped();
            if let Some(a) = mine(&mut st, &stop) {
                a.over = Some(whole);
                a.file = None;
            }
            me.news.notify_all();
        });
    }

    /// Whether the copy is there, for a page that has enough for now but still watches at `at`.
    pub(crate) fn still(&self, at: f64) -> Vec<u8> {
        let mut st = self.state.lock();
        st.asked = Some((at, Instant::now()));
        self.news.notify_all();
        told(json!({"done": st.ended == Some(true)}), &[])
    }

    /// The pieces from `from` seconds on, once there are any; an empty answer after `WAIT`.
    pub(crate) fn part(self: &Arc<Self>, from: f64) -> Vec<u8> {
        let until = Instant::now() + WAIT;
        let mut st = self.state.lock();
        st.asked = Some((from, Instant::now()));
        self.news.notify_all();
        loop {
            if st.ended == Some(false) {
                return told(json!({"failed": true}), &[]);
            }
            if st.recipe.as_ref().is_some_and(|r| r.duration.is_none()) {
                return plain();
            }
            if let Some(recipe) = st.recipe.clone() {
                let done = st.ended == Some(true);
                let Some(run) = st.run_for(from) else {
                    self.go_ahead(&mut st, from);
                    continue;
                };
                let pieces = run.at(from).to_vec();
                let last = pieces.last().map_or(from, |p| p.to);
                let end = run.over == Some(true) && last >= run.end() - SAME;
                if !pieces.is_empty() || end {
                    let (path, head) = (run.path.clone(), run.head.clone());
                    // the file stays as it is where it was written
                    drop(st);
                    let Some(bytes) = read(&path, head, &pieces) else { return nothing_yet() };
                    let said = json!({"duration": recipe.duration, "video": recipe.video, "sound": recipe.sound, "from": pieces.first().map_or(from, |p| p.from), "to": last, "end": end, "done": done});
                    return told(said, &bytes);
                }
            }
            if self.news.wait_until(&mut st, until).timed_out() {
                return nothing_yet();
            }
        }
    }

    /// The copy is there, or won't be. Its pieces stay for those who watch them; `stopped`: whoever asks next begins anew.
    pub(crate) fn leave(self: &Arc<Self>, made: bool, stopped: bool) {
        let watched = {
            let mut st = self.state.lock();
            st.ended = Some(made);
            !stopped && !st.left()
        };
        self.news.notify_all();
        if !watched {
            return self.gone();
        }
        let me = self.clone();
        std::thread::spawn(move || {
            while !me.state.lock().left() {
                std::thread::sleep(LEFT / 4);
            }
            me.gone();
        });
    }

    fn gone(self: &Arc<Self>) {
        let mut going = GOING.lock();
        if going.get(&self.place).is_some_and(|m| Arc::ptr_eq(m, self)) {
            going.remove(&self.place);
        }
        drop(going);
        let mut st = self.state.lock();
        (st.whole, st.ahead) = (None, None);
    }
}

/// `head` and what the file has of `pieces`, which are beside each other.
fn read(path: &Path, head: Vec<u8>, pieces: &[Piece]) -> Option<Vec<u8>> {
    let mut out = if pieces.is_empty() { vec![] } else { head };
    let Some(first) = pieces.first() else { return Some(out) };
    let from = out.len();
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(first.at)).ok()?;
    let len: usize = pieces.iter().map(|p| p.len).sum();
    f.take(len as u64).read_to_end(&mut out).ok().filter(|n| *n == len)?;
    mp4::begin_at_zero(&mut out[from..]);
    Some(out)
}

/// Removes what programs that ended left in the folder.
pub(super) fn tidy(folder: &Path) {
    static DONE: LazyLock<Mutex<std::collections::HashSet<PathBuf>>> = LazyLock::new(Default::default);
    if !DONE.lock().insert(folder.to_path_buf()) {
        return;
    }
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let unfinished = f.file_name().to_str().is_some_and(|n| n.ends_with(UNFINISHED) || n.ends_with(".part.mp4"));
        if unfinished && f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > LONGEST) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}
