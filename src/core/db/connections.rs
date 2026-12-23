//! Which databases this process has open, so that one whose drive went away opens again only once every earlier connection to it has ended.
//! SQLite shares what it knows of a file between a process's connections: through an older one, a new one would go on with the file that is gone.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use parking_lot::Mutex;

#[derive(Default)]
struct Use {
    count: usize,
    lost: bool,
}

static USES: LazyLock<Mutex<HashMap<PathBuf, Use>>> = LazyLock::new(Default::default);

/// Counts as one connection for as long as it lives.
pub struct Open(PathBuf);

impl Open {
    pub(super) fn new(path: &Path) -> Result<Open, String> {
        let mut uses = USES.lock();
        let u = uses.entry(path.to_path_buf()).or_default();
        if u.lost && u.count > 0 {
            return Err("This library is still closing after its drive went away. Try again in a moment.".into());
        }
        u.lost = false;
        u.count += 1;
        Ok(Open(path.to_path_buf()))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let mut uses = USES.lock();
        let Some(u) = uses.get_mut(&self.0) else { return };
        u.count -= 1;
        if u.count == 0 && !u.lost {
            uses.remove(&self.0);
        }
    }
}

/// The drive with this database went away: nothing connects to it until what is connected now has ended.
pub fn lose(path: &Path) {
    USES.lock().entry(path.to_path_buf()).or_default().lost = true;
}

/// Whether no connection to this database is left.
pub fn ended(path: &Path) -> bool {
    USES.lock().get(path).is_none_or(|u| u.count == 0)
}
