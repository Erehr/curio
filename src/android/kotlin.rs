//! Calls of the app's Kotlin objects from any thread.

use std::sync::OnceLock;

use jni::objects::{GlobalRef, JClass};
use jni::{JNIEnv, JavaVM};

use crate::core::system::logging;

/// Only the thread that begins the process finds the app's classes by their names.
pub(super) struct Kotlin(OnceLock<(JavaVM, GlobalRef)>);

impl Kotlin {
    pub(super) const fn new() -> Kotlin {
        Kotlin(OnceLock::new())
    }

    /// Finds the object `name`, on the thread that begins the process. Answers whether it is there.
    pub(super) fn begin(&self, env: &mut JNIEnv, name: &str) -> bool {
        let found = env.find_class(format!("io/github/erehr/curio/{name}")).and_then(|class| Ok((env.get_java_vm()?, env.new_global_ref(class)?)));
        match found {
            Ok(kotlin) => self.0.set(kotlin).is_ok(),
            Err(e) => {
                logging::error(&format!("Android's {name}: {e}"));
                false
            }
        }
    }

    pub(super) fn call<T>(&self, f: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>) -> Option<T> {
        let (vm, class) = self.0.get()?;
        let mut env = vm.attach_current_thread().ok()?;
        let class: &JClass = class.as_obj().into();
        let done = env.with_local_frame(8, |env| f(env, class));
        done.inspect_err(|e| {
            let _ = env.exception_clear();
            logging::warn(&format!("a call to Android: {e}"));
        })
        .ok()
    }
}
