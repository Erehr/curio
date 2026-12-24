//! What Android's notifications tell of (`Notices.kt`): what was added, or couldn't be, while the app isn't on show, and a question that waits for the person. Android lets no app come forward by itself, so a tap on one does.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use jni::objects::JValue;
use jni::JNIEnv;
use parking_lot::Mutex;
use serde_json::Value;
use tauri::Emitter;

use crate::android::api::{self, Front};
use crate::android::kotlin::Kotlin;
use crate::android::{host, APP};
use crate::core::import::notices::{self, Notice};
use crate::core::system::app_dirs::config_dir;
use crate::core::system::{locale, logging, rest};

/// Notices whose taps are still answered.
const KEPT: usize = 50;
/// Below it are those of `Notices.kt`.
static LAST: AtomicI32 = AtomicI32::new(100);

static NOTICES: Kotlin = Kotlin::new();
/// The notices shown, by the number of their notification.
static SHOWN: Mutex<VecDeque<(i32, Notice)>> = Mutex::new(VecDeque::new());

pub(super) fn begin(env: &mut JNIEnv) {
    if NOTICES.begin(env, "Notices") {
        notices::set_sink(Box::new(|n| {
            if !rest::on_show() && notices::wanted(&settings(), n.kind, false) {
                notices::gather(n, present);
            }
        }));
    }
}

fn settings() -> Value {
    std::fs::read(config_dir().join("ui-settings.json")).ok().and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default()
}

fn present(n: Notice) {
    let (title, text, _) = notices::words(&n);
    let id = LAST.fetch_add(1, Ordering::Relaxed);
    {
        let mut shown = SHOWN.lock();
        shown.push_back((id, n));
        if shown.len() > KEPT {
            shown.pop_front();
        }
    }
    show("added", id, &title, &text);
}

fn show(channel: &str, id: i32, title: &str, text: &str) {
    let _ = NOTICES.call(|env, class| {
        let (channel, title, text) = (env.new_string(channel)?, env.new_string(title)?, env.new_string(text)?);
        env.call_static_method(class, "show", "(Ljava/lang/String;ILjava/lang/String;Ljava/lang/String;)V", &[(&channel).into(), JValue::Int(id), (&title).into(), (&text).into()])?.v()
    });
}

/// A question that waits in the app, told of until this is dropped.
pub(super) struct Question(i32);

impl Question {
    /// `None` while the app is on show, where the person sees it.
    pub(super) fn ask(op: &str, args: &Value) -> Option<Question> {
        if rest::on_show() {
            return None;
        }
        let said = |k: &str| args[k].as_str().unwrap_or_default().to_string();
        let (title, text) = match op {
            "pair.ask" => (locale::text("notice.pair", &[("name", &said("name"))]), locale::text("notice.pairCode", &[("code", &said("code"))])),
            _ => (locale::text("notice.question", &[]), locale::text("notice.questionHint", &[])),
        };
        let id = LAST.fetch_add(1, Ordering::Relaxed);
        show("questions", id, &title, &text);
        Some(Question(id))
    }
}

impl Drop for Question {
    fn drop(&mut self) {
        let _ = NOTICES.call(|env, class| env.call_static_method(class, "drop", "(I)V", &[JValue::Int(self.0)])?.v());
    }
}

/// A notification was tapped, which brought the app forward: it shows what was added, in its library.
pub(super) fn tapped(id: i32) {
    let Some(n) = SHOWN.lock().iter().find(|s| s.0 == id).map(|s| s.1.clone()) else { return };
    std::thread::spawn(move || {
        if host::on_show().as_ref() != Some(&n.library) {
            // the page goes to it, and has to be told once it listens
            if !until(api::has_page) {
                return;
            }
            let _ = APP.get().map(|app| app.emit("open", &n.library));
            if !until(|| host::on_show().as_ref() == Some(&n.library)) {
                return;
            }
        }
        if let Err(e) = notices::reveal(&Front::default(), &n) {
            logging::warn(&format!("showing what a notification tells of: {e}"));
        }
    });
}

/// Waits a few seconds for something the page does.
fn until(done: impl Fn() -> bool) -> bool {
    (0..60).any(|_| {
        let done = done();
        if !done {
            std::thread::sleep(Duration::from_millis(250));
        }
        done
    })
}
