//! Videos converted for players on other devices. One may take an hour, so conversions have places of their own, apart from what is ready to be shown, and all who ask for the same video wait for one conversion.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::{watch, Semaphore};

use crate::core::media::live;
use crate::core::remote::service::{Shares, Using};
use crate::core::session::media::Conversion;

/// Each may use the whole computer.
const AT_ONCE: usize = 2;
/// How often one that has no place yet looks for another nobody waits for.
const LOOK: Duration = Duration::from_secs(1);
/// How long someone who asks again later waits first: most videos only get another container.
const AWHILE: Duration = Duration::from_secs(20);
/// How long a video stays wanted that a copy of the library elsewhere asks for now and then (`keeper::CONVERTING`).
const ASKED: Duration = Duration::from_secs(150);

type Made = Option<Result<PathBuf, String>>;

struct Going {
    told: watch::Sender<Made>,
    stop: Arc<AtomicBool>,
    has_place: Arc<AtomicBool>,
    /// When it was last asked for by someone who doesn't wait.
    asked: Option<Instant>,
}

impl Going {
    fn ended(&self) -> Made {
        self.told.borrow().clone()
    }

    fn is_asked_for(&self) -> bool {
        self.asked.is_some_and(|t| t.elapsed() < ASKED)
    }
}

pub(super) struct Conversions {
    places: Arc<Semaphore>,
    going: Mutex<HashMap<PathBuf, Going>>,
}

impl Conversions {
    pub(super) fn new() -> Arc<Conversions> {
        Arc::new(Conversions { places: Arc::new(Semaphore::new(AT_ONCE)), going: Default::default() })
    }

    /// The copy, once it is made.
    pub(super) async fn made(self: &Arc<Self>, host: &Arc<dyn Shares>, c: Conversion) -> Result<PathBuf, String> {
        let mut told = {
            let mut going = self.going.lock();
            going.retain(|place, g| *place != c.place() || g.ended().is_none());
            self.go(&mut going, host, c).told.subscribe()
        };
        let made = told.wait_for(Option::is_some).await.ok().and_then(|m| m.clone());
        made.unwrap_or_else(|| Err("the conversion was stopped".into()))
    }

    /// The same for someone who asks again later: nothing yet when it takes longer than `AWHILE`. One that has a place goes on until then.
    pub(super) async fn soon(self: &Arc<Self>, host: &Arc<dyn Shares>, c: Conversion) -> Made {
        let key = c.place();
        let mut told = {
            let mut going = self.going.lock();
            let g = self.go(&mut going, host, c);
            g.asked = Some(Instant::now());
            g.told.subscribe()
        };
        let made = tokio::time::timeout(AWHILE, told.wait_for(Option::is_some)).await.ok().map(|m| m.ok().and_then(|m| m.clone()));
        let mut going = self.going.lock();
        match made {
            Some(made) => {
                going.retain(|place, g| *place != key || g.ended().is_none());
                Some(made.unwrap_or_else(|| Err("the conversion was stopped".into())))
            }
            None => {
                // others may wait to watch theirs
                going.get_mut(&key).filter(|g| !g.has_place.load(Ordering::Relaxed)).into_iter().for_each(|g| g.asked = None);
                None
            }
        }
    }

    /// Has it made for someone who watches it meanwhile and asks again and again.
    pub(super) fn follow(self: &Arc<Self>, host: &Arc<dyn Shares>, c: Conversion) {
        // one that was made, or can't be, is watched a while longer
        if live::of(&c.place()).is_some_and(|m| m.is_over()) {
            return;
        }
        let mut going = self.going.lock();
        going.retain(|place, g| *place != c.place() || g.ended().is_none());
        self.go(&mut going, host, c).asked = Some(Instant::now());
    }

    /// The conversion under way, or a new one.
    fn go<'a>(self: &Arc<Self>, going: &'a mut HashMap<PathBuf, Going>, host: &Arc<dyn Shares>, c: Conversion) -> &'a mut Going {
        going.entry(c.place()).or_insert_with(|| {
            let g = Going { told: watch::Sender::new(None), stop: Default::default(), has_place: Default::default(), asked: None };
            tokio::spawn(self.clone().convert(host.clone(), c, g.told.clone(), g.stop.clone(), g.has_place.clone()));
            g
        })
    }

    /// Goes on when everyone has left, since they may come back, until another needs the place.
    async fn convert(self: Arc<Self>, host: Arc<dyn Shares>, c: Conversion, told: watch::Sender<Made>, stop: Arc<AtomicBool>, has_place: Arc<AtomicBool>) {
        let place = self.places.clone().acquire_owned();
        tokio::pin!(place);
        let place = loop {
            tokio::select! {
                got = &mut place => break got,
                _ = tokio::time::sleep(LOOK) => self.end_unwanted(),
            }
            if stop.load(Ordering::Relaxed) {
                return;
            }
        };
        has_place.store(true, Ordering::Relaxed);
        let (key, using, stopped) = (c.place(), Using::new(&host), stop.clone());
        let made = tokio::task::spawn_blocking(move || {
            let _held = (place, using);
            c.run(&stopped)
        });
        let made = made.await.unwrap_or_else(|e| Err(e.to_string()));
        let mut going = self.going.lock();
        // a stopped one was taken off, and the video may have been asked for again; why one failed stays for who asks again later
        if !stop.load(Ordering::Relaxed) && !(made.is_err() && going.get(&key).is_some_and(|g| g.asked.is_some())) {
            going.remove(&key);
        }
        told.send_replace(Some(made));
    }

    fn end_unwanted(&self) {
        self.going.lock().retain(|_, g| {
            let wanted = g.told.receiver_count() > 0 || g.is_asked_for();
            if !wanted {
                g.stop.store(true, Ordering::Relaxed);
            }
            wanted
        });
    }
}
