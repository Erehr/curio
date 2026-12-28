//! The computer or phone: files and folders, where Curio keeps its data, other processes, the network and the log.

pub mod app_dirs;
pub mod clipboard;
pub mod filesystem;
pub mod locale;
pub mod logging;
pub mod net;
pub mod phone;
pub mod process;
pub mod rest;
#[cfg(any(feature = "desktop", feature = "server"))]
pub mod scripting;
