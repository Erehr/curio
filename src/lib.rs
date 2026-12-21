//! Curio — a local-first, filesystem-first digital asset manager.
//! `core` is the engine (no UI dependencies); `desktop` is the Tauri shell that hosts the Vue/OpenVue window from `web/`.

pub mod core;
#[cfg(feature = "desktop")]
pub mod desktop;
