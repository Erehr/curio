//! A library shown on other devices, in the window's own contract: the commands of `core::session::calls`, chosen API operations, the files of `core::session::routes` and the window's `lib` events. Plugins' pages come with them (`pages`).

pub(crate) mod feed;
mod pages;
pub(crate) mod router;
pub(crate) mod service;
pub(crate) mod sharing;
mod uploads;
