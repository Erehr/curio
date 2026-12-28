//! A library shown on other devices, in the window's own contract: the commands of `core::session::calls`, chosen API operations, the files of `core::session::routes` and the window's `lib` events. Plugins' pages come with them (`pages`). The other end is a browser, or Curio itself through `client`.

pub(crate) mod adopt;
pub(crate) mod auto_transfer;
pub(crate) mod away;
pub(crate) mod calling;
pub(crate) mod carrier;
pub(crate) mod client;
pub(crate) mod computers;
mod conversions;
pub(crate) mod copies;
pub(crate) mod feed;
#[cfg(feature = "android")]
pub(crate) mod here;
pub(crate) mod keeper;
pub(crate) mod kept;
pub(crate) mod network;
pub(crate) mod opened;
pub(crate) mod outbox;
mod overlay;
mod pages;
mod pushing;
pub(crate) mod replica;
pub(crate) mod router;
#[cfg(feature = "android")]
pub(crate) mod sending;
pub(crate) mod service;
pub(crate) mod sharing;
pub(crate) mod snapshot;
pub(crate) mod tls;
mod transfers;
mod uploads;
