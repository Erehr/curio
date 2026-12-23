//! Videos converted for players on other devices. One may take an hour, so conversions have places of their own, apart from what is ready to be shown, and all who ask for the same video wait for one conversion.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::{watch, Semaphore};

use crate::core::remote::service::{Shares, Using};
use crate::core::session::media::Conversion;

/// Each may use the whole computer.
const AT_ONCE: usize = 2;
/// How often one that has no place yet looks for another nobody waits for.
const LOOK: Duration = Duration::from_secs(1);

type Made = Option<Result<PathBuf, String>>;

struct Going {
    told: watch::Sender<Made>,
    stop: Arc<AtomicBool>,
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
            if let Some(g) = going.get(&c.place()) {
                g.told.subscribe()
            } else {
                let (tx, rx) = watch::channel(None);
                let stop = Arc::new(AtomicBool::new(false));
                going.insert(c.place(), Going { told: tx.clone(), stop: stop.clone() });
                tokio::spawn(self.clone().convert(host.clone(), c, tx, stop));
                rx
            }
        };
        let made = told.wait_for(Option::is_some).await.ok().and_then(|m| m.clone());
        made.unwrap_or_else(|| Err("the conversion was stopped".into()))
    }

    /// Goes on when everyone has left, since they may come back, until another needs the place.
    async fn convert(self: Arc<Self>, host: Arc<dyn Shares>, c: Conversion, told: watch::Sender<Made>, stop: Arc<AtomicBool>) {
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
        let (key, using, stopped) = (c.place(), Using::new(&host), stop.clone());
        let made = tokio::task::spawn_blocking(move || {
            let _held = (place, using);
            c.run(&stopped)
        });
        let made = made.await.unwrap_or_else(|e| Err(e.to_string()));
        let mut going = self.going.lock();
        // a stopped one was taken off, and the video may have been asked for again
        if !stop.load(Ordering::Relaxed) {
            going.remove(&key);
        }
        told.send_replace(Some(made));
    }

    fn end_unwanted(&self) {
        self.going.lock().retain(|_, g| {
            let wanted = g.told.receiver_count() > 0;
            if !wanted {
                g.stop.store(true, Ordering::Relaxed);
            }
            wanted
        });
    }
}
