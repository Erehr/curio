//! Curio — a local-first, filesystem-first digital asset manager.
//! `core` is the engine (no UI dependencies); `desktop` is the Tauri shell that hosts the Vue/OpenVue window from `web/`; `server` keeps libraries for other devices on a computer without a desktop; `android` shows them on a phone.

// a build without the desktop uses a part of the engine; the desktop's finds what nothing uses
#![cfg_attr(not(feature = "desktop"), allow(dead_code))]

pub mod core;
#[cfg(all(feature = "android", target_os = "android"))]
mod android;
#[cfg(feature = "desktop")]
pub mod desktop;
#[cfg(feature = "server")]
pub mod server;
