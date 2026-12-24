//! Whether the app may work now. On a phone it works while it is on show and no longer: out of sight, what is under way ends its step and waits until the app is back, which `src/android/native.rs` tells. The API there keeps it at work, but for what asks other computers by itself. A program on a computer never rests.

use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

/// A look at another app for a moment interrupts nothing.
const LINGER: Duration = Duration::from_secs(10);

struct Now {
    /// None while the app is on show.
    rests_from: Option<Instant>,
    /// How often it came on show.
    shown: u64,
    /// How many are sending files the person shared with the app.
    sending: usize,
    /// Android keeps the app running, so it works out of sight too.
    kept: bool,
}

impl Now {
    fn out_of_sight(&self) -> bool {
        self.rests_from.is_some_and(|from| from <= Instant::now())
    }

    fn rests(&self) -> bool {
        !self.kept && self.out_of_sight()
    }
}

static NOW: Mutex<Now> = Mutex::new(Now { rests_from: None, shown: 0, sending: 0, kept: false });
static CHANGED: Condvar = Condvar::new();

/// The app is on show, or no longer.
pub fn shown(shown: bool) {
    let mut now = NOW.lock();
    now.rests_from = (!shown).then(|| Instant::now() + LINGER);
    now.shown += u64::from(shown);
    CHANGED.notify_all();
}

/// How often the app came on show, for what may have changed while it wasn't, however short that was.
pub fn times_shown() -> u64 {
    NOW.lock().shown
}

/// The process began without a window, as it does to send what was shared.
pub fn unseen() {
    NOW.lock().rests_from = Some(Instant::now());
}

/// Android keeps the app running from now on, or no longer.
pub fn keep(on: bool) {
    NOW.lock().kept = on;
    CHANGED.notify_all();
}

pub fn resting() -> bool {
    NOW.lock().rests()
}

pub fn on_show() -> bool {
    NOW.lock().rests_from.is_none()
}

/// Whether the app wasn't on show for a while, when it asks other computers nothing by itself.
pub fn out_of_sight() -> bool {
    NOW.lock().out_of_sight()
}

/// Stands still until the app is on show, unless `over` says that the work isn't wanted any more.
pub fn wait_for_sight(over: impl Fn() -> bool) {
    let mut now = NOW.lock();
    while now.out_of_sight() && !over() {
        CHANGED.wait(&mut now);
    }
}

/// Held while files the person shared are sent, the one thing that goes on out of sight.
pub struct Sending(());

pub fn sending() -> Sending {
    NOW.lock().sending += 1;
    CHANGED.notify_all();
    Sending(())
}

impl Drop for Sending {
    fn drop(&mut self) {
        NOW.lock().sending -= 1;
    }
}

pub fn sends() -> bool {
    NOW.lock().sending > 0
}

/// Stands still while the app rests, unless `over` says that the work isn't wanted any more.
pub fn wait(over: impl Fn() -> bool) {
    let mut now = NOW.lock();
    while now.rests() && !over() {
        CHANGED.wait(&mut now);
    }
}

/// The same between two steps of a job of the library, which goes on when files are sent: those come in after it.
pub fn step(over: impl Fn() -> bool) {
    let mut now = NOW.lock();
    while now.rests() && now.sending == 0 && !over() {
        CHANGED.wait(&mut now);
    }
}

/// Has those who wait ask again whether their work is wanted.
pub fn stir() {
    drop(NOW.lock());
    CHANGED.notify_all();
}
