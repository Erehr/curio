//! Curio's notices of what was added to a library, and of what an add from outside couldn't, as the system's notifications: a click shows the items in Curio; one that couldn't add has a button that keeps a copy or tries again.
//! The process that made the add shows them, a background holder too; Windows reports a click only while the notification is on screen, not from its list.

use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;
use tauri::Manager;
use tauri_plugin_notification::{Action, ActionPerformed, ActionType, NotificationExt};

use crate::core::api;
use crate::core::import::notices::{self, Kind, Notice};
use crate::core::remote::network::Place;
use crate::core::{library::instance, system::logging};

const KEPT: usize = 50;
/// About as long as the system shows a notification: a background holder stays that long for a click on it.
const ON_SCREEN: Duration = Duration::from_secs(10);
static SOUND: &[u8] = include_bytes!("notify.wav");

/// The notices shown, by notification id, for the clicks on them.
static SHOWN: Mutex<Vec<(i32, Notice)>> = Mutex::new(Vec::new());
static LAST: Mutex<Option<Instant>> = Mutex::new(None);

/// The language the buttons were last labelled in.
static BUTTONS: Mutex<String> = Mutex::new(String::new());

/// The buttons a notice can carry, labelled in the language shown now; registered again, under the same ids, when it has changed since.
fn label_buttons(app: &tauri::AppHandle) {
    let now = crate::core::system::locale::current();
    let mut done = BUTTONS.lock();
    if *done == now {
        return;
    }
    let one = |kind: &str, id: &str, label: String| ActionType::builder(kind).actions(vec![Action::builder(id, label).build()]).build();
    let types = vec![one("already", "keep", crate::core::system::locale::text("notice.keepBoth", &[])), one("failed", "again", crate::core::system::locale::text("notice.retry", &[]))];
    if app.notification().register_action_types(types).is_ok() {
        *done = now;
    }
}

/// Notices go to the system's notifications from now on.
pub fn install(app: &tauri::AppHandle) {
    let n = app.notification();
    label_buttons(app);
    let a = app.clone();
    let _ = n.on_action(move |p: &ActionPerformed| {
        let Some(id) = p.notification().map(|n| n.id()) else { return };
        let Some(notice) = SHOWN.lock().iter().find(|s| s.0 == id).map(|s| s.1.clone()) else { return };
        let action = if p.action_id() == "tap" { "show".to_string() } else { p.action_id().to_string() };
        let a = a.clone();
        std::thread::spawn(move || {
            if let Err(e) = act(&a, &notice, &action) {
                logging::warn(&format!("notice {action}: {e}"));
            }
        });
    });
    let app = app.clone();
    notices::set_sink(Box::new(move |n| show(&app, n)));
}

/// Whether a notice shown here may still be clicked.
pub fn showing() -> bool {
    notices::gathering() || LAST.lock().is_some_and(|t| t.elapsed() < ON_SCREEN)
}

fn read_ui() -> Value {
    crate::desktop::settings::read_ui_settings().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn main_focused(app: &tauri::AppHandle) -> bool {
    app.get_window("main").is_some_and(|w| w.is_focused().unwrap_or(false))
}

fn sound_enabled(kind: Kind) -> bool {
    let ui = read_ui();
    if !ui["notifySound"].as_bool().unwrap_or(true) || !ui["notifySoundOs"].as_bool().unwrap_or(true) {
        return false;
    }
    let key = if kind == Kind::Failed { "error" } else { "import" };
    ui["notifySoundEvents"][key].as_bool().unwrap_or(true)
}

fn play_sound() {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        let _ = unsafe { PlaySoundW(PCWSTR(SOUND.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
    }
    #[cfg(unix)]
    {
        std::thread::spawn(|| {
            // in a folder of the user's own, as in the shared temporary one another user could have put something else under this name
            let path = crate::core::system::app_dirs::data_dir().join("notify.wav");
            if std::fs::metadata(&path).map(|m| m.len()).ok() != Some(SOUND.len() as u64) && crate::core::system::filesystem::write_whole(&path, SOUND).is_err() {
                return;
            }
            let players: &[&str] = if cfg!(target_os = "macos") { &["afplay"] } else { &["paplay", "pw-play", "aplay"] };
            for bin in players {
                if std::process::Command::new(bin).arg(&path).status().is_ok_and(|s| s.success()) {
                    break;
                }
            }
        });
    }
}

fn wanted(app: &tauri::AppHandle, kind: Kind) -> bool {
    // a test run's windows never have the keyboard, so every add would reach the desktop
    if crate::desktop::background() {
        return false;
    }
    notices::wanted(&read_ui(), kind, main_focused(app))
}

/// Tells of what a library just added.
pub fn added(app: &tauri::AppHandle, n: Notice) {
    show(app, n);
}

fn show(app: &tauri::AppHandle, n: Notice) {
    if !wanted(app, n.kind) {
        return;
    }
    let app = app.clone();
    notices::gather(n, move |n| present(&app, n));
}

fn present(app: &tauri::AppHandle, n: Notice) {
    if n.kind != Kind::Added {
        label_buttons(app);
    }
    let (title, text, kind) = notices::words(&n);
    let id = fastrand::i32(1..i32::MAX);
    let notice_kind = n.kind;
    {
        let mut shown = SHOWN.lock();
        shown.push((id, n));
        let surplus = shown.len().saturating_sub(KEPT);
        shown.drain(..surplus);
    }
    *LAST.lock() = Some(Instant::now());
    let mut b = app.notification().builder().id(id).title(title).body(text);
    if let Some(k) = kind {
        b = b.action_type_id(k);
    }
    if let Err(e) = b.show() {
        logging::warn(&format!("no notification: {e}"));
    } else if sound_enabled(notice_kind) && !(notice_kind == Kind::Added && main_focused(app)) {
        play_sound();
    }
}

/// A click on a notice (show) or its button: keep both or retry.
fn act(app: &tauri::AppHandle, n: &Notice, action: &str) -> Result<(), String> {
    let host = crate::desktop::api_host::AppHost::new(app.clone());
    // its window comes forward or opens; the items are found there by the person
    if action == "show" && Place::of(&n.library).is_some() {
        return api::Host::change_library(&host, api::LibraryChange::Open(n.library.clone())).map(|_| ());
    }
    let mine = api::Host::library(&host).is_some_and(|l| api::same_path(&l, &n.library));
    if !mine {
        return Err(format!("{} is no longer open here", instance::library_name(&n.library)));
    }
    match action {
        "again" | "keep" => {
            let (data, hub) = (api::Host::data_dir(&host), api::Host::events(&host));
            crate::core::api::with_library(&host, |lib| Ok(lib.downloads(&data, hub.clone()).again(&n.again, action == "keep"))).map(|_| ())
        }
        "show" => {
            crate::desktop::app_windows::show_library_window(app);
            notices::reveal(&host, n)
        }
        other => Err(format!("No action {other}")),
    }
}
