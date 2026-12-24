//! The way to Android's decoders (`Decoders.kt`), which `core::media::android` reads files with.

use std::os::fd::{IntoRawFd, OwnedFd};
use std::sync::OnceLock;

use jni::objects::{GlobalRef, JClass, JValue};
use jni::{JNIEnv, JavaVM};

use crate::core::media::android::{self, Way};
use crate::core::system::logging;

/// Only the thread that begins the process finds the app's classes by their names.
static KOTLIN: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();

pub(super) fn begin(env: &mut JNIEnv) {
    let found = env.find_class("io/github/erehr/curio/Decoders").and_then(|class| Ok((env.get_java_vm()?, env.new_global_ref(class)?)));
    match found {
        Ok(kotlin) => {
            let _ = KOTLIN.set(kotlin);
            android::begin(Way { ask, done: || tell("done"), end: || tell("end") });
        }
        Err(e) => logging::error(&format!("Android's decoders: {e}")),
    }
}

fn ask(what: &str, to: OwnedFd) -> bool {
    call(|env, class| {
        let what = env.new_string(what)?;
        // Kotlin closes it
        let to = JValue::Int(to.into_raw_fd());
        env.call_static_method(class, "ask", "(Ljava/lang/String;I)Z", &[(&what).into(), to])?.z()
    })
    .unwrap_or(false)
}

fn tell(what: &str) {
    let _ = call(|env, class| env.call_static_method(class, what, "()V", &[])?.v());
}

fn call<T>(f: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>) -> Option<T> {
    let (vm, class) = KOTLIN.get()?;
    let mut env = vm.attach_current_thread().ok()?;
    let class: &JClass = class.as_obj().into();
    let done = env.with_local_frame(8, |env| f(env, class));
    done.inspect_err(|e| {
        let _ = env.exception_clear();
        logging::warn(&format!("asking Android's decoders: {e}"));
    })
    .ok()
}
