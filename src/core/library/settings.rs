//! A library's own settings, with their defaults.

use std::path::PathBuf;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use crate::core::db::Db;
use crate::core::library::paths::LibraryPaths;
use crate::core::system::filesystem::{solid_state, volume_of};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum HashPolicy {
    /// Full content hashes only when looking for duplicates (default).
    OnDemand,
    /// Hash files below the size limit as they are indexed.
    SmallFiles,
    /// Hash everything in the background.
    Always,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibrarySettings {
    #[serde(default = "default_hash_policy")]
    pub hash_policy: HashPolicy,
    #[serde(default = "default_hash_small_limit_mb")]
    pub hash_small_limit_mb: u64,
    #[serde(default = "default_cache_limit_mb")]
    pub cache_limit_mb: u64,
    #[serde(default = "default_thumb_workers")]
    pub thumb_workers: usize,
    #[serde(default = "default_watch_folders")]
    pub watch_folders: bool,
    #[serde(default = "default_maintenance_minutes")]
    pub maintenance_minutes: u64,
    /// Watched folders and their rules.
    #[serde(default)]
    pub auto_import: crate::core::import::auto_import::AutoImportConfig,
    /// Checked backups of this library kept in the destination; 0 keeps all.
    #[serde(default = "default_backup_keep")]
    pub backup_keep: usize,
    /// Back up when the library changed and the last backup is this old; 0 = only by hand.
    #[serde(default = "default_backup_every_hours")]
    pub backup_every_hours: u64,
    /// Where backups go; empty = the library's own `backups` folder.
    #[serde(default)]
    pub backup_dir: String,
    /// How a second file of the same name in one folder of the managed store is numbered.
    #[serde(default)]
    pub name_suffix: crate::core::store::SuffixStyle,
    /// What importing or dropping does when a file name already exists in the target folder: `skip` (default), `ask`, `keep` or `replace`.
    #[serde(default = "default_import_clash")]
    pub import_clash: String,
    /// A camera RAW file and the JPEG or HEIC of the same name beside it: `off` keeps both as items, `jpeg` or `raw` makes that one the item.
    #[serde(default = "default_raw_pairs")]
    pub raw_pairs: String,
    /// Tags, ratings, titles and descriptions that other programs wrote into pictures and `.xmp` files are read.
    #[serde(default)]
    pub read_tags: bool,
}

fn default_hash_policy() -> HashPolicy {
    HashPolicy::OnDemand
}

fn default_hash_small_limit_mb() -> u64 {
    64
}

fn default_cache_limit_mb() -> u64 {
    4096
}

fn default_thumb_workers() -> usize {
    std::thread::available_parallelism().map(|n| n.get().saturating_sub(1).clamp(1, 6)).unwrap_or(2)
}

/// More threads than `default_thumb_workers` where every file is on an SSD, with a quarter of the processor left to the rest.
fn workers_for(db: &Db) -> usize {
    let usual = default_thumb_workers();
    let places: std::collections::HashMap<String, PathBuf> = db.roots().unwrap_or_default().into_iter().filter(|r| r.enabled).map(|r| PathBuf::from(r.path)).map(|p| (volume_of(&p), p)).collect();
    if places.is_empty() || places.values().any(|p| solid_state(p) != Some(true)) {
        return usual;
    }
    std::thread::available_parallelism().map_or(usual, |n| (n.get() * 3 / 4).clamp(usual, 12))
}

fn default_watch_folders() -> bool {
    true
}

fn default_maintenance_minutes() -> u64 {
    30
}

fn default_raw_pairs() -> String {
    "off".into()
}

fn default_import_clash() -> String {
    "skip".into()
}

fn default_backup_keep() -> usize {
    10
}

fn default_backup_every_hours() -> u64 {
    24
}

impl Default for LibrarySettings {
    fn default() -> Self {
        LibrarySettings {
            hash_policy: default_hash_policy(),
            hash_small_limit_mb: default_hash_small_limit_mb(),
            cache_limit_mb: default_cache_limit_mb(),
            thumb_workers: default_thumb_workers(),
            watch_folders: default_watch_folders(),
            maintenance_minutes: default_maintenance_minutes(),
            auto_import: Default::default(),
            backup_keep: default_backup_keep(),
            backup_every_hours: default_backup_every_hours(),
            backup_dir: String::new(),
            name_suffix: Default::default(),
            import_clash: default_import_clash(),
            raw_pairs: default_raw_pairs(),
            read_tags: false,
        }
    }
}

impl LibrarySettings {
    /// Parses a stored settings JSON object field by field, keeping defaults only for keys this build can't parse.
    pub fn from_map(map: &Map<String, Value>) -> Self {
        let mut s = Self::default();
        fn read<T: serde::de::DeserializeOwned>(map: &Map<String, Value>, key: &str, out: &mut T) {
            if let Some(v) = map.get(key) {
                if let Ok(parsed) = serde_json::from_value(v.clone()) {
                    *out = parsed;
                }
            }
        }
        read(map, "hash_policy", &mut s.hash_policy);
        read(map, "hash_small_limit_mb", &mut s.hash_small_limit_mb);
        read(map, "cache_limit_mb", &mut s.cache_limit_mb);
        read(map, "thumb_workers", &mut s.thumb_workers);
        read(map, "watch_folders", &mut s.watch_folders);
        read(map, "maintenance_minutes", &mut s.maintenance_minutes);
        read(map, "auto_import", &mut s.auto_import);
        read(map, "backup_keep", &mut s.backup_keep);
        read(map, "backup_every_hours", &mut s.backup_every_hours);
        read(map, "backup_dir", &mut s.backup_dir);
        read(map, "name_suffix", &mut s.name_suffix);
        read(map, "import_clash", &mut s.import_clash);
        read(map, "raw_pairs", &mut s.raw_pairs);
        read(map, "read_tags", &mut s.read_tags);
        s
    }

    /// Sets what isn't stored in `map` and depends on the drives of the library.
    pub fn fit(mut self, map: &Map<String, Value>, db: &Db) -> Self {
        if !map.contains_key("thumb_workers") {
            self.thumb_workers = workers_for(db);
        }
        self
    }

    /// Where the backups of the library at `paths` go.
    pub fn backup_dest(&self, paths: &LibraryPaths) -> PathBuf {
        let custom = self.backup_dir.trim();
        if custom.is_empty() {
            return paths.backups.clone();
        }
        // several libraries may share one destination
        PathBuf::from(custom).join(paths.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "library".into()))
    }

    pub fn parse_stored(text: Option<&str>) -> (Map<String, Value>, Self) {
        let raw = text.and_then(|s| serde_json::from_str::<Map<String, Value>>(s).ok()).unwrap_or_default();
        let parsed = Self::from_map(&raw);
        (raw, parsed)
    }
}
