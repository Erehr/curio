//! A library's events as its windows get them, here and on other devices: `lib` with `{ kind, … }`.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::core::library::changes::Changed;
use crate::core::library::LibEvent;
use crate::core::model::AssetId;
use crate::core::said::Said;

/// Thumbnails made and changes go out together at most this often: a large add makes thousands of them in a few seconds, and one event each kept the page busy handling and redrawing.
const EVERY: Duration = Duration::from_millis(100);

pub(crate) struct ToWindow<T: Fn(Value)> {
    tell: T,
    thumbs: Vec<AssetId>,
    ids: Vec<AssetId>,
    changed: bool,
    structure: bool,
    requery: bool,
    reshaped: bool,
    sent: Instant,
}

impl<T: Fn(Value)> ToWindow<T> {
    pub(crate) fn new(tell: T) -> Self {
        ToWindow { tell, thumbs: vec![], ids: vec![], changed: false, structure: false, requery: false, reshaped: false, sent: Instant::now().checked_sub(EVERY).unwrap_or_else(Instant::now) }
    }

    /// Takes the next event, or `None` when none came for a moment. `target`: the window alone meant to show a notice.
    pub(crate) fn hear(&mut self, ev: Option<&LibEvent>, target: impl Fn(&Said) -> Option<&'static str>) {
        let event = match ev {
            None => return self.send_due(),
            Some(LibEvent::Changed(c)) => {
                self.changed(c);
                return self.send_due();
            }
            Some(LibEvent::ThumbReady(id)) => {
                self.thumbs.push(*id);
                return self.send_due();
            }
            Some(LibEvent::Progress(m)) => json!({"kind": "info", "text": m.text(), "said": m}),
            Some(LibEvent::Done(m)) => json!({"kind": "done", "text": m.text(), "said": m, "target": target(m)}),
            Some(LibEvent::Warning(m)) => json!({"kind": "warn", "text": m.text(), "said": m}),
            Some(LibEvent::Error(m)) => json!({"kind": "error", "text": m.text(), "said": m, "target": target(m)}),
            // a location's scan starting or ending: its sidebar row shows it under way
            Some(LibEvent::Scan(n)) if n.files == 0 || n.done.is_some() => json!({"kind": "scan", "location": n.location, "done": n.done.is_some()}),
            Some(LibEvent::Scan(_)) => return,
            Some(LibEvent::Status) => json!({"kind": "status"}),
            Some(LibEvent::Downloads) => json!({"kind": "downloads"}),
            Some(LibEvent::DownloadCancel(items)) => json!({"kind": "download-cancel", "items": items}),
            Some(LibEvent::List(name)) => json!({"kind": "list", "name": name}),
        };
        // what waits goes first, so the window sees events in order
        self.send();
        (self.tell)(event);
    }

    fn changed(&mut self, c: &Changed) {
        self.changed = true;
        self.ids.extend(c.all_ids());
        self.structure |= c.sidebar();
        self.requery |= c.requery;
        self.reshaped |= c.reshaped;
    }

    /// Sends what waits once `EVERY` has passed since the last send: the first after a quiet spell goes at once.
    fn send_due(&mut self) {
        if self.sent.elapsed() >= EVERY {
            self.send();
        }
    }

    fn send(&mut self) {
        if self.thumbs.is_empty() && !self.changed {
            return;
        }
        if !self.thumbs.is_empty() {
            (self.tell)(json!({"kind": "thumbs", "ids": std::mem::take(&mut self.thumbs)}));
        }
        if self.changed {
            self.ids.sort_unstable();
            self.ids.dedup();
            (self.tell)(json!({"kind": "changed", "ids": std::mem::take(&mut self.ids), "structure": self.structure, "requery": self.requery, "reshaped": self.reshaped}));
            (self.changed, self.structure, self.requery, self.reshaped) = (false, false, false, false);
        }
        self.sent = Instant::now();
    }
}
