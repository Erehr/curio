//! The window's `lib` events, for windows on other devices.

use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::core::system::phone;

/// Events a connection may fall behind before it is closed; the window behind it then reads everything again.
const BEHIND: usize = 256;

pub(crate) struct Feed(Mutex<broadcast::Sender<Arc<str>>>);

impl Default for Feed {
    fn default() -> Self {
        Feed(Mutex::new(broadcast::channel(BEHIND).0))
    }
}

/// What concerns a window elsewhere: not the plugin pages of this computer's window, nor notices meant for its Settings. The app's own window on a phone's library is one of these, and has its plugins' pages.
fn for_devices(event: &Value) -> bool {
    match event["kind"].as_str() {
        Some("changed" | "thumbs" | "scan" | "status" | "downloads" | "downloaders" | "list") => true,
        Some("info" | "done" | "warn" | "error") => event["target"].is_null(),
        Some("download-cancel") => phone::is_phone(),
        _ => false,
    }
}

impl Feed {
    pub(crate) fn tell(&self, event: &Value) {
        let tx = self.0.lock();
        if tx.receiver_count() > 0 && for_devices(event) {
            let _ = tx.send(event.to_string().into());
        }
    }

    pub(super) fn listen(&self) -> broadcast::Receiver<Arc<str>> {
        self.0.lock().subscribe()
    }

    /// The library is closing: whoever listens is let go.
    pub(crate) fn end(&self) {
        *self.0.lock() = broadcast::channel(BEHIND).0;
    }
}
