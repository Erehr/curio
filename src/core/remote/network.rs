//! The other computers whose libraries are opened here, with the sign-in each gave: `network.json` beside `app.json`, which holds this computer's own libraries only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::system::{app_dirs, filesystem, logging};

/// How long a change waits for another process's.
const WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Network {
    pub(crate) computers: Vec<Computer>,
    /// The library a window was last on, when that was one of these: its folder's name (`Place`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) current: Option<String>,
    /// Part of every address the window reads from (`client::Door`); it stays the same so the web view finds again what it kept.
    pub(crate) door: String,
    /// The most that files opened from other computers may take here, in bytes (`kept`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cache: Option<u64>,
    /// Whether copies are kept up to date where that may cost something too (`net::metered`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) mobile: bool,
    /// What a newer Curio wrote.
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Computer {
    /// `Sharing::hub` there.
    pub(crate) id: String,
    pub(crate) name: String,
    /// Its certificate (`tls::fingerprint`).
    pub(crate) fingerprint: String,
    pub(crate) token: String,
    /// This computer's id in its list of devices.
    pub(crate) device: String,
    /// Where it was found or says it is, the one that answered last first.
    pub(crate) addresses: Vec<String>,
    pub(crate) libraries: Vec<Shared>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

/// A library a computer shares, as it last said.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Shared {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) icon: Option<String>,
    pub(crate) color: Option<String>,
    /// Left out of this computer's list of libraries.
    pub(crate) hidden: bool,
    /// What of it is kept here, by the name of a `Keep`.
    #[serde(skip_serializing_if = "String::is_empty")]
    keep: String,
    /// Whether **Everything** has the files at the library's locations too, and not only those in the library itself.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) copy_locations: bool,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

/// What this computer keeps of another one's library, so that it can be used without that one (`keeper`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keep {
    Off,
    /// Its database and thumbnails, with the files chosen one by one.
    Catalog,
    Everything,
}

impl Keep {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Keep::Off => "off",
            Keep::Catalog => "catalog",
            Keep::Everything => "everything",
        }
    }

    pub(crate) fn named(name: &str) -> Option<Keep> {
        [Keep::Off, Keep::Catalog, Keep::Everything].into_iter().find(|k| k.name() == name)
    }
}

/// Why nothing can be done with a library that isn't in the list.
pub(crate) const GONE: &str = "This library is no longer in the list";

/// Room for opened files when none was chosen.
const CACHE: u64 = if cfg!(target_os = "android") { 1 << 30 } else { 5 << 30 };

impl Computer {
    pub(crate) fn new(id: String, name: String, fingerprint: String, addresses: Vec<String>) -> Computer {
        Computer { id, name, fingerprint, addresses, ..Default::default() }
    }

    /// Takes what it says it shares now, with what was chosen for each library here; answers whether that changed anything. One of which something is kept stays in the list when it is no longer shared, since its copy may be all there is.
    pub(crate) fn shares(&mut self, mut there: Vec<Shared>) -> bool {
        for l in &mut there {
            if let Some(before) = self.libraries.iter().find(|x| x.id == l.id) {
                (l.hidden, l.copy_locations) = (before.hidden, before.copy_locations);
                l.keep.clone_from(&before.keep);
            }
        }
        there.extend(self.libraries.iter().filter(|l| l.keep() != Keep::Off && !there.iter().any(|x| x.id == l.id)).cloned().collect::<Vec<_>>());
        let changed = self.libraries != there;
        self.libraries = there;
        changed
    }
}

impl Shared {
    /// As a computer sent it: only what this version knows of it is kept, under an id in one case.
    pub(crate) fn received(&mut self) {
        self.extra.clear();
        self.keep.clear();
        (self.hidden, self.copy_locations) = (false, false);
        self.id.make_ascii_lowercase();
    }

    pub(crate) fn keep(&self) -> Keep {
        Keep::named(&self.keep).unwrap_or(Keep::Off)
    }

    pub(crate) fn set_keep(&mut self, keep: Keep, locations: bool) {
        self.keep = if keep == Keep::Off { String::new() } else { keep.name().into() };
        self.copy_locations = locations && keep == Keep::Everything;
    }
}

impl Network {
    pub(crate) fn computer(&self, id: &str) -> Option<&Computer> {
        self.computers.iter().find(|c| c.id == id)
    }

    pub(crate) fn library(&self, place: &Place) -> Option<&Shared> {
        self.computer(&place.computer)?.libraries.iter().find(|l| l.id == place.library)
    }

    /// The computer of a library that is still in the list.
    pub(crate) fn there(&self, place: &Place) -> Result<&Computer, String> {
        self.library(place).and_then(|_| self.computer(&place.computer)).ok_or_else(|| GONE.into())
    }

    pub(crate) fn library_mut(&mut self, place: &Place) -> Option<&mut Shared> {
        self.computers.iter_mut().find(|c| c.id == place.computer)?.libraries.iter_mut().find(|l| l.id == place.library)
    }

    pub(crate) fn cache_limit(&self) -> u64 {
        self.cache.unwrap_or(CACHE)
    }
}

/// One library of one computer. In its folder a window on it leaves what a window on a library of this computer leaves in the library's own (`library::instance`), so others find it the same way.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) computer: String,
    pub(crate) library: String,
}

/// Ids name folders and are parts of addresses here, and come from elsewhere.
pub(crate) fn id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl Place {
    pub(crate) fn new(computer: &str, library: &str) -> Place {
        Place { computer: computer.into(), library: library.into() }
    }

    pub(crate) fn name(&self) -> String {
        format!("{}.{}", self.computer, self.library)
    }

    pub(crate) fn named(name: &str) -> Option<Place> {
        name.split_once('.').filter(|(c, l)| id_ok(c) && id_ok(l)).map(|(c, l)| Place::new(c, l))
    }

    pub(crate) fn folder(&self) -> PathBuf {
        folders().join(self.name())
    }

    /// The library a path stands for where a list has both kinds.
    pub(crate) fn of(path: &Path) -> Option<Place> {
        path.parent().filter(|p| *p == folders()).and_then(|_| Place::named(path.file_name()?.to_str()?))
    }
}

fn folders() -> PathBuf {
    app_dirs::config_dir().join("network")
}

fn path() -> PathBuf {
    app_dirs::config_dir().join("network.json")
}

fn read() -> Result<Network, String> {
    match std::fs::read_to_string(path()) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("network.json can't be read: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Network::default()),
        Err(e) => Err(format!("network.json can't be read: {e}")),
    }
}

pub(crate) fn load() -> Network {
    read().unwrap_or_else(|e| {
        logging::error(&e);
        Network::default()
    })
}

/// Notes the library a window is on now, for the next start to show again; None for one of this computer's own. Most people have no others, and get no file about them.
pub(crate) fn note_current(place: Option<&Place>) {
    let now = place.map(Place::name);
    if load().current == now {
        return;
    }
    let noted = change(|n| {
        n.current = now;
        Ok(())
    });
    if let Err(e) = noted {
        logging::warn(&e);
    }
}

/// Loads, changes and saves the file with no other process changing it meanwhile; nothing is saved when `f` fails or changes nothing.
pub(crate) fn change<T>(f: impl FnOnce(&mut Network) -> Result<T, String>) -> Result<T, String> {
    let _one = filesystem::lock_for_change(&app_dirs::config_dir().join("network.json.lock"), WAIT).map_err(|_| "Network libraries not changed: another Curio window is still changing them")?;
    let mut n = read().or_else(|e| {
        // kept for the person to look at, as app.json is
        std::fs::rename(path(), path().with_extension("json.damaged")).map(|_| Network::default()).map_err(|_| e)
    })?;
    let before = serde_json::to_vec_pretty(&n).unwrap_or_default();
    let out = f(&mut n)?;
    let text = serde_json::to_vec_pretty(&n).map_err(|e| e.to_string())?;
    if text != before {
        filesystem::write_private(&path(), &text).map_err(|e| format!("Network libraries not changed: {e}"))?;
    }
    Ok(out)
}
