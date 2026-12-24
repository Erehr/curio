//! The way to Android's decoders (`Decoders.kt`), which `core::media::android` reads files with.

use std::os::fd::{IntoRawFd, OwnedFd};

use jni::objects::JValue;
use jni::JNIEnv;

use crate::android::kotlin::Kotlin;
use crate::core::media::android::{self, Way};

static DECODERS: Kotlin = Kotlin::new();

pub(super) fn begin(env: &mut JNIEnv) {
    if DECODERS.begin(env, "Decoders") {
        android::begin(Way { ask, done: || tell("done"), end: || tell("end") });
    }
}

fn ask(what: &str, to: OwnedFd) -> bool {
    DECODERS
        .call(|env, class| {
            let what = env.new_string(what)?;
            // Kotlin closes it
            let to = JValue::Int(to.into_raw_fd());
            env.call_static_method(class, "ask", "(Ljava/lang/String;I)Z", &[(&what).into(), to])?.z()
        })
        .unwrap_or(false)
}

fn tell(what: &str) {
    let _ = DECODERS.call(|env, class| env.call_static_method(class, what, "()V", &[])?.v());
}
