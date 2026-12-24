//! What Android's notifications tell of (`Notices.kt`): what was added, or couldn't be, while the app isn't on show, and a question that waits for the person. Android lets no app come forward by itself, so a tap on one does.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use jni::objects::JValue;
use jni::JNIEnv;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{Emitter, Manager};

use crate::android::api::{self, Front};
use crate::android::kotlin::Kotlin;
use crate::android::{App, APP};
use crate::core::import::notices::{self, Notice};
use crate::core::remote::network::Place;
use crate::core::system::app_dirs::config_dir;
use crate::core::system::{filesystem, locale, logging, rest};

/// Notices whose taps are still answered.
const KEPT: usize = 50;
/// Up to it are those of `Notices.kt`.
const FIRST: i32 = 100;

static NOTICES: Kotlin = Kotlin::new();
/// The notices shown, kept in a file as their notifications outlive the process.
static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Shown {
    /// The number of the last notification.
    last: i32,
    /// By the number of their notification.
    notices: VecDeque<(i32, Notice)>,
}

impl Shown {
    fn with<T>(f: impl FnOnce(&mut Shown) -> T) -> T {
        f(SHOWN.lock().get_or_insert_with(|| filesystem::read_json(&file()).unwrap_or_default()))
    }

    fn next(&mut self) -> i32 {
        self.last = self.last.max(FIRST) + 1;
        self.last
    }
}

fn file() -> PathBuf {
    config_dir().join("notices.json")
}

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
    let (id, old) = Shown::with(|shown| {
        let id = shown.next();
        shown.notices.push_back((id, n));
        let old = if shown.notices.len() > KEPT { shown.notices.pop_front() } else { None };
        let noted = serde_json::to_vec(&shown).map_err(Into::into).and_then(|text| filesystem::write_whole(&file(), &text));
        if let Err(e) = noted {
            logging::warn(&format!("what a notification tells of isn't known once Curio ends: {e}"));
        }
        (id, old)
    });
    if let Some((old, _)) = old {
        drop_one(old);
    }
    show("added", id, &title, &text);
}

fn drop_one(id: i32) {
    let _ = NOTICES.call(|env, class| env.call_static_method(class, "drop", "(I)V", &[JValue::Int(id)])?.v());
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
        let id = Shown::with(Shown::next);
        show("questions", id, &title, &text);
        Some(Question(id))
    }
}

impl Drop for Question {
    fn drop(&mut self) {
        drop_one(self.0);
    }
}

/// A notification was tapped, which brought the app forward: it shows what was added, in its library.
pub(super) fn tapped(id: i32) {
    let Some(n) = Shown::with(|shown| shown.notices.iter().find(|s| s.0 == id).map(|s| s.1.clone())) else { return };
    let elsewhere = Place::of(&n.library).is_some();
    // the page says by itself what wasn't sent
    if elsewhere && n.items.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        if !until(api::page_hears) {
            return;
        }
        let Some(app) = APP.get() else { return };
        let there = || app.state::<App>().at().as_ref() == Some(&n.library);
        if !there() {
            // the page goes to it, and has to be told once it listens
            let _ = app.emit("open", &n.library);
        }
        if !until(|| there() && api::has_page()) {
            return;
        }
        // a library of another computer answers no calls here
        if elsewhere {
            let _ = app.emit("reveal", &n.items);
        } else if let Err(e) = notices::reveal(&Front::default(), &n) {
            logging::warn(&format!("showing what a notification tells of: {e}"));
        }
    });
}

/// Waits for something the page does, which may only just begin.
fn until(done: impl Fn() -> bool) -> bool {
    (0..120).any(|_| {
        let done = done();
        if !done {
            std::thread::sleep(Duration::from_millis(250));
        }
        done
    })
}
