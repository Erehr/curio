//! What Kotlin calls (`app/android/app/src/main/java/io/github/erehr/curio/Native.kt`).

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Once;
use std::time::Duration;

use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint};
use jni::JNIEnv;
use parking_lot::Mutex;
use serde_json::Value;
use tauri::Emitter;
use tokio_util::sync::CancellationToken;

use crate::android::{api, decoders, host, libraries, notices, APP, BACK};
use crate::core::config::ensure_installation_id;
use crate::core::model::set_installation_id;
use crate::core::remote::client;
use crate::core::remote::sending::{self, QUEUE};
use crate::core::system::phone::{set_shared, Access};
use crate::core::system::{app_dirs, logging, net, rest};

/// Ends the wait of `send`.
static STOP: Mutex<Option<CancellationToken>> = Mutex::new(None);

fn text(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

/// The process began, for its window or for work in the background: where the app may keep its files, what the person calls this phone, and the languages they read, the best first and with colons between.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_start(mut env: JNIEnv, _: JClass, files: JString, cache: JString, name: JString, languages: JString) {
    std::env::set_var("TMPDIR", text(&mut env, &cache));
    std::env::set_var("COMPUTERNAME", host::device_name(text(&mut env, &name)));
    std::env::set_var("LANGUAGE", text(&mut env, &languages));
    app_dirs::init_at(&PathBuf::from(text(&mut env, &files)));
    logging::init_file(&app_dirs::config_dir().join("curio.log"));
    logging::log_panics();
    rest::unseen();
    set_installation_id(ensure_installation_id());
    decoders::begin(&mut env);
    notices::begin(&mut env);
    host::begin();
    sending::tidy();
    libraries::tidy();
    api::claim();
}

/// Whether Android is to keep the app running while another is used.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_keeps(_: JNIEnv, _: JClass) -> jboolean {
    api::on() as jboolean
}

/// Android ended the app earlier and shows it again now, as if it had been there all along.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_back(_: JNIEnv, _: JClass) {
    BACK.store(true, Ordering::Relaxed);
}

/// The person tapped the notification with this number.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_tapped(_: JNIEnv, _: JClass, id: jint) {
    notices::tapped(id);
}

#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_localNetwork(_: JNIEnv, _: JClass, allowed: jboolean) {
    net::keep_off_local_network(allowed == 0);
    if allowed != 0 {
        QUEUE.kick();
    }
}

#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_network(_: JNIEnv, _: JClass) {
    net::on_network();
}

/// Whether what is loaded now may cost the person something.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_metered(_: JNIEnv, _: JClass, metered: jboolean) {
    net::on_metered(metered != 0);
}

/// What the app may do with the storage the phone's apps share, and where that is. Told as the process begins, and when it may have changed.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_storage(mut env: JNIEnv, _: JClass, access: JString, volumes: JString) {
    let access = match text(&mut env, &access).as_str() {
        "all" => Access::All,
        "pictures" => Access::Pictures,
        "chosen" => Access::Chosen,
        _ => Access::Nothing,
    };
    let volumes: Vec<PathBuf> = text(&mut env, &volumes).lines().map(PathBuf::from).collect();
    let changed = set_shared(volumes, access);
    // once, as the process begins: a move that goes on later isn't left over
    static TIDY: Once = Once::new();
    TIDY.call_once(host::tidy);
    if changed {
        std::thread::spawn(|| host::look_again(true));
    }
}

/// Other apps changed files there.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_storageChanged(_: JNIEnv, _: JClass) {
    host::look_again(false);
}

/// The window is on show, or no longer.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_shown(_: JNIEnv, _: JClass, shown: jboolean) {
    host::seen(shown != 0);
}

/// Another app gave something, which is whole now in `shared/<id>`.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_given(mut env: JNIEnv, _: JClass, id: JString) {
    let id = text(&mut env, &id);
    let invited = sending::invitation(&id);
    let told = if let Some(link) = invited {
        *super::INVITED.lock() = Some(link.clone());
        ("invited", Value::from(link))
    } else {
        ("shared", Value::Null)
    };
    if let Some(app) = APP.get() {
        let _ = app.emit(told.0, told.1);
    }
}

/// Sends what waits, for as long as something moves and `patience` seconds more. Answers whether nothing is left.
#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_send(_: JNIEnv, _: JClass, patience: jint) -> jboolean {
    let _on = rest::sending();
    let stop = CancellationToken::new();
    *STOP.lock() = Some(stop.clone());
    QUEUE.kick();
    client::runtime().block_on(async {
        tokio::select! {
            done = QUEUE.settled(Duration::from_secs(patience.max(0) as u64)) => done as jboolean,
            _ = stop.cancelled() => 0,
        }
    })
}

#[no_mangle]
extern "system" fn Java_io_github_erehr_curio_Native_stopWaiting(_: JNIEnv, _: JClass) {
    if let Some(stop) = STOP.lock().take() {
        stop.cancel();
    }
}
