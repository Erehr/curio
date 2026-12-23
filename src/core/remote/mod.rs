//! A library shown on other devices, in the window's own contract: the commands of `core::session::calls`, chosen API operations, the files of `core::session::routes` and the window's `lib` events. Plugins' pages come with them (`pages`). The other end is a browser, or Curio itself through `client`.

pub(crate) mod client;
mod conversions;
pub(crate) mod feed;
pub(crate) mod network;
mod pages;
pub(crate) mod router;
pub(crate) mod service;
pub(crate) mod sharing;
pub(crate) mod tls;
mod uploads;
